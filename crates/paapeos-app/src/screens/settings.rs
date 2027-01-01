//! The settings screens (ADR 30): Services, Network, Certificates, People,
//! Communications, Interface, Reports and History, each a list first and one item in detail. Every
//! button and form is an action of the catalog that carries the version
//! the screen was built from, so a save over a newer one is refused.

use super::Texts;
use crate::actions::catalog::{
    SETTINGS_DISABLE, SETTINGS_INTERFACE, SETTINGS_NETWORK, SETTINGS_REMOVE, SETTINGS_RESTORE,
    SETTINGS_SERVICE,
};
use paapeos_core::config::ServiceEntry;
use paapeos_core::model::{time, Health, Module};
use paapeos_core::presentation::format;
use paapeos_core::presentation::i18n::{Lang, TextKey};
use paapeos_core::presentation::icons::icon_name;
use paapeos_core::presentation::ui::{
    Block, Card, CardCommand, CardStyle, Cell, Choice, Column, Command, Fact, Field, FieldKind,
    Screen, Since, Status, Target, Tone,
};
use paapeos_core::service::{AdapterInfo, Capability, TokenUse};
use paapeos_core::settings::{
    credential_files, names_people, view, LeftOut, NamedInFile, Origin, Overlay, PersonChange,
    SectionLayout, ServiceChange, SettingsPart, Version,
};
use paapeos_core::shell::launcher::Shelf;
use paapeos_core::whereabouts::Found;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

mod access;
mod comms;
mod file;
mod people;
mod reports;
mod sign_in;

pub use access::{access, who_may_use, Thing, ACCESS_ITEM};
pub use comms::{comms, comms_route};
pub use people::{people, person, People};
pub use reports::reports;
pub use sign_in::sign_in;

/// What every settings screen is built from.
pub struct Basis<'a> {
    /// The file, as read at start.
    pub file: &'a toml::Table,
    /// What runs.
    pub merged: &'a toml::Table,
    /// The version current now.
    pub current: &'a Version,
    /// Why the overlay is not what runs, when it is not.
    pub ignored: Option<&'a str>,
    /// `[settings] enabled`.
    pub enabled: bool,
    /// The settings saved here that do not fit the file.
    pub left_out: &'a [LeftOut],
    /// What the file gives by name to users made here, for who reads the
    /// roster.
    pub named: &'a [NamedInFile],
}

impl Basis<'_> {
    fn overlay(&self) -> &Overlay {
        &self.current.overlay
    }

    fn origin(&self, key: &str) -> Origin {
        self.overlay().origin(self.file, key)
    }

    /// Whether the setting `key`, saved here, does not fit the file.
    #[must_use]
    pub fn is_left_out(&self, key: &str) -> bool {
        self.left_out.iter().any(|one| one.key == key)
    }
}

/// A place of the settings.
fn place(part: SettingsPart, item: Option<&str>) -> Target {
    Target::Settings {
        part,
        item: item.map(str::to_string),
    }
}

fn open(text: impl Into<String>, part: SettingsPart, item: Option<&str>) -> Cell {
    Cell::Open {
        text: text.into(),
        target: place(part, item),
    }
}

fn call(id: &str, version: u64, extra: Value) -> Command {
    let mut arguments = Map::new();
    arguments.insert("version".into(), json!(version));
    if let Value::Object(more) = extra {
        arguments.extend(more);
    }
    Command::call(id, Value::Object(arguments))
}

/// `command`, asking first: what ends somebody's access or takes something
/// away is never one press (ADR 32).
fn asking(tx: &Texts<'_>, key: &str, name: &str, command: Command) -> Command {
    command.confirmed(tx.t(key).replace("{name}", name))
}

fn button(label: String, command: Command) -> Cell {
    Cell::Command { label, command }
}

fn text_field(name: &str, label: String, value: String, hint: Option<String>) -> Field {
    Field {
        value,
        hint,
        ..Field::new(name, label, FieldKind::Text)
    }
}

/// The choice every form ends with: try first (the default), or save.
fn test_or_save(tx: &Texts<'_>) -> Field {
    Field {
        required: true,
        ..Field::new(
            "dry_run",
            tx.t("action.title"),
            FieldKind::Choice {
                options: vec![
                    Choice::new("true", tx.t("settings.then_test")),
                    Choice::new("false", tx.t("shell.save")),
                ],
            },
        )
    }
}

fn origin_text(tx: &Texts<'_>, basis: &Basis<'_>, key: &str) -> String {
    match basis.origin(key) {
        Origin::Here if view(basis.file).contains_key(key) => {
            tx.t("settings.origin.here_over_file")
        }
        origin => tx.t(&format!("settings.origin.{}", origin.slug())),
    }
}

/// Who may change settings here: an operator, when changes are taken.
fn may_change(tx: &Texts<'_>, basis: &Basis<'_>) -> bool {
    basis.enabled && tx.caller.is_some_and(|caller| caller.role.may_act())
}

/// Whether the caller reads the roster and who may use what: an operator
/// person, never a viewer or a program (ADR 44).
#[must_use]
pub fn reads_roster(tx: &Texts<'_>) -> bool {
    tx.asker.reads_roster()
}

/// What every part starts with: why the overlay is not applied, or that
/// changes are off.
fn header(tx: &Texts<'_>, basis: &Basis<'_>) -> Vec<Block> {
    header_saying(tx, basis, true)
}

/// [`header`]; `each` setting left out is told there, or listed after it.
fn header_saying(tx: &Texts<'_>, basis: &Basis<'_>, each: bool) -> Vec<Block> {
    let mut blocks = Vec::new();
    if let Some(why) = basis.ignored {
        blocks.push(Block::Notice {
            title: tx.t("settings.ignored"),
            tone: Tone::Failed,
            text: tx.t("settings.ignored_text"),
            detail: Some(why.to_string()),
            code: Some("paaped settings reset".into()),
        });
    } else if !basis.enabled {
        blocks.push(Block::Notice {
            title: tx.t("settings.read_only"),
            tone: Tone::NotConfigured,
            text: tx.t("settings.read_only_text"),
            detail: None,
            code: Some("[settings]\nenabled = true".into()),
        });
    }
    blocks.extend(file::unfit(tx, basis, each));
    blocks
}

/// The keys changed here whose name starts with one of `prefixes`, with
/// their file's value and the button back to it.
fn changed_here(tx: &Texts<'_>, basis: &Basis<'_>, prefixes: &[&str]) -> Option<Block> {
    let now = view(basis.merged);
    let file = view(basis.file);
    let keys: Vec<String> = basis
        .overlay()
        .keys()
        .into_iter()
        .filter(|key| prefixes.iter().any(|prefix| key.starts_with(prefix)))
        .collect();
    if keys.is_empty() {
        return None;
    }
    let may = may_change(tx, basis);
    let rows = keys
        .iter()
        .map(|key| {
            let mut row = vec![
                Cell::code(key.clone()),
                now.get(key).map_or_else(
                    || Cell::text(tx.t("settings.left_out")),
                    |v| Cell::code(v.clone()),
                ),
                file.get(key).map_or_else(
                    || Cell::text(tx.t("settings.origin.default")),
                    |v| Cell::code(v.clone()),
                ),
            ];
            if may {
                row.push(button(
                    tx.t("settings.back_to_file"),
                    file::back(tx, basis, key),
                ));
            }
            row
        })
        .collect();
    let mut columns = vec![
        Column::text(tx.t("settings.key")),
        Column::text(tx.t("settings.value_now")),
        Column::text(tx.t("settings.value_file")),
    ];
    if may {
        columns.push(Column::text(String::new()));
    }
    Some(Block::Table {
        title: tx.t("settings.changed_here"),
        note: Some(tx.t("settings.changed_here_note")),
        columns,
        rows,
    })
}

fn screen(
    tx: &Texts<'_>,
    module: Module,
    part: Option<SettingsPart>,
    blocks: Vec<Block>,
) -> Screen {
    let title = match part {
        Some(part) => tx.t(&format!("settings.part.{}", part.slug())),
        None => tx.t("settings.title"),
    };
    Screen {
        module,
        title,
        blocks,
    }
}

/// The settings' first page: one line per part.
#[must_use]
pub fn index(tx: &Texts<'_>, basis: &Basis<'_>) -> Screen {
    let mut blocks = header_saying(tx, basis, false);
    let rows = SettingsPart::ALL
        .iter()
        // Reports are read by operators alone.
        .filter(|part| {
            **part != SettingsPart::Reports || tx.caller.is_some_and(|caller| caller.role.may_act())
        })
        .map(|part| {
            vec![
                open(tx.t(&format!("settings.part.{}", part.slug())), *part, None),
                Cell::text(tx.t(&format!("settings.part_about.{}", part.slug()))),
            ]
        })
        .collect();
    blocks.extend(file::left_out(tx, basis));
    blocks.push(Block::Table {
        title: String::new(),
        note: Some(tx.t("settings.about")),
        columns: vec![Column::text(String::new()), Column::text(String::new())],
        rows,
    });
    screen(tx, Module::Overview, None, blocks)
}

/// A page the caller may not open, or that is not there.
#[must_use]
pub fn refused(tx: &Texts<'_>, key: &str) -> Screen {
    screen(
        tx,
        Module::Overview,
        None,
        vec![Block::Notice {
            title: String::new(),
            tone: Tone::Failed,
            text: tx.t(key),
            detail: None,
            code: None,
        }],
    )
}

/// One service as the Services list shows it.
pub struct ServiceRow {
    /// Its entry: from the file, or from here.
    pub entry: ServiceEntry,
    /// Its health now; `None` when it is disabled.
    pub health: Option<Health>,
    /// Where it runs, and what opens it.
    pub found: Found,
}

/// The services whose `runs_on` names a machine that they were not found on:
/// what was found is what the screens say, and this is said here alone.
fn on_other_machines(tx: &Texts<'_>, rows: &[ServiceRow]) -> Option<Block> {
    let rows: Vec<Vec<Cell>> = rows
        .iter()
        .filter_map(|row| {
            let declared = row.found.declared.as_deref()?;
            Some(vec![
                open(
                    row.entry.display_name(),
                    SettingsPart::Services,
                    Some(&row.entry.id),
                ),
                Cell::text(declared),
                Cell::text(row.found.machines.join(", ")),
            ])
        })
        .collect();
    (!rows.is_empty()).then(|| Block::Table {
        title: tx.t("settings.elsewhere"),
        note: Some(tx.t("settings.elsewhere_note")),
        columns: vec![
            Column::text(tx.t("settings.name")),
            Column::text(tx.t("settings.runs_on")),
            Column::text(tx.t("services.machine")),
        ],
        rows,
    })
}

/// The services: each with its state and origin; the adapters to add one
/// from; what was changed here.
#[must_use]
pub fn services(
    tx: &Texts<'_>,
    basis: &Basis<'_>,
    rows: &[ServiceRow],
    adapters: &[AdapterInfo],
) -> Screen {
    let mut blocks = header(tx, basis);
    blocks.extend(file::named(tx, basis, None, |one| {
        one.key
            .trim_start_matches("access.")
            .starts_with("services.")
    }));
    let file_origin = tx.t("settings.origin.file");
    let listed = rows
        .iter()
        .map(|row| {
            let key = paapeos_core::settings::service_key(&row.entry.id);
            let from = origin_text(tx, basis, &key);
            Card {
                title: row.entry.display_name().to_string(),
                icon: icon_name(&row.entry.adapter).map(str::to_string),
                subtitle: row.entry.url.clone(),
                status: Some(match row.health {
                    Some(health) => tx.status(health),
                    None => Status {
                        health: Health::Unknown,
                        label: tx.t(if basis.is_left_out(&key) {
                            "settings.unfit.state"
                        } else {
                            "settings.disabled"
                        }),
                    },
                }),
                // Where most come from is not said of each.
                footer: (from != file_origin).then_some(from),
                target: Some(place(SettingsPart::Services, Some(&row.entry.id))),
                ..Card::default()
            }
        })
        .collect::<Vec<_>>();
    if listed.is_empty() {
        blocks.push(tx.empty(String::new()));
    } else {
        blocks.push(Block::Cards {
            title: String::new(),
            style: CardStyle::Row,
            cards: listed,
        });
    }
    blocks.extend(on_other_machines(tx, rows));
    if may_change(tx, basis) {
        blocks.push(Block::Cards {
            title: tx.t("settings.add_service"),
            style: CardStyle::Row,
            cards: adapters
                .iter()
                .map(|adapter| Card {
                    title: adapter.name.clone(),
                    icon: icon_name(&adapter.name).map(str::to_string),
                    subtitle: Some(tx.adapter_summary(adapter)),
                    target: Some(place(
                        SettingsPart::Services,
                        Some(&format!("new:{}", adapter.name)),
                    )),
                    ..Card::default()
                })
                .collect(),
        });
    }
    blocks.extend(changed_here(tx, basis, &["services."]));
    screen(tx, Module::Services, Some(SettingsPart::Services), blocks)
}

/// That a service gives no pictures of its titles, and which setting of that
/// program it is, in the words its adapter has for it.
#[must_use]
pub fn without_pictures(tx: &Texts<'_>, entry: &ServiceEntry) -> Block {
    let said = tx
        .t("settings.no_pictures_text")
        .replace("{name}", entry.display_name());
    let key = format!("adapter.{}.pictures", entry.adapter);
    let turn_on = tx.i18n.has(tx.lang, &key).then(|| tx.t(&key));
    Block::Notice {
        title: tx.t("settings.no_pictures"),
        tone: Tone::Empty,
        text: [Some(said), turn_on]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" "),
        detail: None,
        code: None,
    }
}

fn option_text(value: &toml::Value) -> String {
    match value {
        toml::Value::String(text) => text.clone(),
        other => serde_json::to_string(other).unwrap_or_else(|_| other.to_string()),
    }
}

/// The fields of a service's form, from its adapter's own spec: only
/// what the adapter reads. A credential file is never filled in.
fn service_fields(
    tx: &Texts<'_>,
    adapter: &AdapterInfo,
    entry: Option<&ServiceEntry>,
) -> Vec<Field> {
    let value = |text: Option<&String>| text.cloned().unwrap_or_default();
    let mut fields = Vec::new();
    if entry.is_none() {
        fields.push(Field {
            required: true,
            hint: Some(tx.t("settings.id_hint")),
            ..Field::new("id", tx.t("settings.id"), FieldKind::Text)
        });
    }
    fields.push(text_field(
        "name",
        tx.t("settings.name"),
        value(entry.and_then(|e| e.name.as_ref())),
        None,
    ));
    fields.push(Field {
        required: adapter.needs_url && entry.is_none(),
        ..text_field(
            "url",
            tx.t("settings.address"),
            value(entry.and_then(|e| e.url.as_ref())),
            Some(tx.t("settings.address_hint")),
        )
    });
    if adapter.token != TokenUse::None {
        let current = entry
            .and_then(|e| e.token_file.as_ref())
            .map(|p| p.display().to_string());
        fields.push(Field {
            required: adapter.token == TokenUse::Required && entry.is_none(),
            ..text_field(
                "token_file",
                tx.t("settings.token_file"),
                String::new(),
                Some(match current {
                    Some(path) => format!("{} {path}", tx.t("settings.token_file_hint_now")),
                    None => tx.t("settings.token_file_hint"),
                }),
            )
        });
    }
    fields.push(text_field(
        "runs_on",
        tx.t("settings.runs_on"),
        value(entry.and_then(|e| e.runs_on.as_ref())),
        None,
    ));
    fields.push(text_field(
        "category",
        tx.t("settings.category"),
        value(entry.and_then(|e| e.category.as_ref())),
        Some(tx.t("settings.category_hint")),
    ));
    fields.push(place_field(tx, entry.and_then(|e| e.place)));
    fields.push(text_field(
        "health_path",
        tx.t("settings.health_path"),
        value(entry.and_then(|e| e.health_path.as_ref())),
        None,
    ));
    for option in &adapter.options {
        let now = entry
            .and_then(|e| e.options.get(option))
            .filter(|_| !option.ends_with("_file"))
            .map(option_text)
            .unwrap_or_default();
        fields.push(Field {
            group: Some(tx.t("settings.options")),
            ..text_field(&format!("options.{option}"), option.clone(), now, None)
        });
    }
    fields.push(test_or_save(tx));
    fields
}

/// Where a service stands in the launcher (ADR 92): its kind says it, unless
/// its operator does.
fn place_field(tx: &Texts<'_>, place: Option<Shelf>) -> Field {
    let choice = |value: &str, key: &str| Choice::new(value, tx.t(key));
    let mut options = vec![choice("", "settings.place.kind")];
    options.extend(Shelf::ALL.map(|one| {
        let slug = one.slug();
        choice(slug, &format!("settings.place.{slug}"))
    }));
    Field {
        value: place.map_or_else(String::new, |one| one.to_string()),
        hint: Some(tx.t("settings.place_hint")),
        ..Field::new(
            "place",
            tx.t("settings.place"),
            FieldKind::Choice { options },
        )
    }
}

/// The form that adds a service of `adapter`.
#[must_use]
pub fn new_service(tx: &Texts<'_>, basis: &Basis<'_>, adapter: &AdapterInfo) -> Screen {
    let mut blocks = header(tx, basis);
    blocks.push(Block::Form {
        title: format!("{} · {}", tx.t("settings.add_service"), adapter.name),
        note: Some(tx.adapter_summary(adapter)),
        command: call(
            SETTINGS_SERVICE,
            basis.current.version,
            json!({ "adapter": adapter.name }),
        ),
        fields: service_fields(tx, adapter, None),
        submit: tx.t("shell.save"),
        error: None,
    });
    screen(tx, Module::Services, Some(SettingsPart::Services), blocks)
}

/// One service: what it is and where each value comes from, its form, and
/// what can be done to it.
#[must_use]
pub fn service(
    tx: &Texts<'_>,
    basis: &Basis<'_>,
    row: &ServiceRow,
    adapter: Option<&AdapterInfo>,
    in_file: bool,
) -> Screen {
    let entry = &row.entry;
    let key = paapeos_core::settings::service_key(&entry.id);
    let mut blocks = header(tx, basis);
    let mut facts = vec![
        Fact {
            value: match row.health {
                Some(health) => tx.t(health.text_key()),
                None if basis.is_left_out(&key) => tx.t("settings.unfit.state"),
                None => tx.t("settings.disabled"),
            },
            label: tx.t("settings.state"),
        },
        Fact {
            value: origin_text(tx, basis, &key),
            label: tx.t("settings.origin"),
        },
    ];
    facts.push(Fact {
        value: entry.adapter.clone(),
        label: tx.t("settings.adapter"),
    });
    blocks.push(Block::Hero {
        eyebrow: tx.t("settings.part.services"),
        headline: entry.display_name().to_string(),
        health: row.health.unwrap_or(Health::Unknown),
        facts,
    });
    blocks.extend(file::named(tx, basis, None, |one| {
        one.key.trim_start_matches("access.") == key
    }));
    let mut details = vec![
        vec![
            Cell::text(tx.t("settings.id")),
            Cell::code(entry.id.clone()),
        ],
        vec![
            Cell::text(tx.t("settings.address")),
            Cell::optional(entry.url.as_deref()),
        ],
    ];
    let machines = &row.found.machines;
    let machines = (!machines.is_empty()).then(|| machines.join(", "));
    for (key, value) in [
        ("settings.opens", row.found.opens.clone()),
        ("services.machine", machines),
    ] {
        if let Some(value) = value {
            details.push(vec![Cell::text(tx.t(key)), Cell::text(value)]);
        }
    }
    for (field, path) in credential_files(entry) {
        details.push(vec![
            Cell::text(field),
            Cell::code(path.display().to_string()),
        ]);
    }
    for (label, value) in [
        (tx.t("settings.runs_on"), entry.runs_on.as_deref()),
        (tx.t("settings.category"), entry.category.as_deref()),
        (tx.t("settings.health_path"), entry.health_path.as_deref()),
    ] {
        if let Some(value) = value {
            details.push(vec![Cell::text(label), Cell::text(value)]);
        }
    }
    if let Some(place) = entry.place {
        details.push(vec![
            Cell::text(tx.t("settings.place")),
            Cell::text(tx.t(&format!("settings.place.{place}"))),
        ]);
    }
    for (option, value) in &entry.options {
        if !option.ends_with("_file") {
            details.push(vec![
                Cell::text(format!("options.{option}")),
                Cell::code(option_text(value)),
            ]);
        }
    }
    blocks.push(Block::Table {
        title: tx.t("settings.details"),
        note: None,
        columns: vec![Column::text(String::new()), Column::text(String::new())],
        rows: details,
    });
    if may_change(tx, basis) {
        let version = basis.current.version;
        let mut acts = vec![if row.health.is_some() {
            button(
                tx.t("settings.disable"),
                asking(
                    tx,
                    "settings.ask_disable",
                    &entry.id,
                    call(
                        SETTINGS_DISABLE,
                        version,
                        json!({ "id": entry.id, "disabled": true }),
                    ),
                ),
            )
        } else {
            button(
                tx.t("settings.enable"),
                call(
                    SETTINGS_DISABLE,
                    version,
                    json!({ "id": entry.id, "disabled": false }),
                ),
            )
        }];
        if basis.overlay().sets(&key) && in_file {
            acts.push(button(
                tx.t("settings.back_to_file"),
                file::back(tx, basis, &key),
            ));
        }
        if !in_file {
            acts.push(button(
                tx.t("settings.remove"),
                asking(
                    tx,
                    "settings.ask_remove",
                    &entry.id,
                    call(SETTINGS_REMOVE, version, json!({ "id": entry.id })),
                ),
            ));
        }
        blocks.push(Block::Table {
            title: tx.t("settings.actions"),
            note: None,
            columns: acts.iter().map(|_| Column::text(String::new())).collect(),
            rows: vec![acts],
        });
        if let Some(adapter) = adapter {
            blocks.push(Block::Form {
                title: tx.t("settings.edit"),
                note: Some(tx.t("settings.edit_note")),
                command: call(SETTINGS_SERVICE, version, json!({ "id": entry.id })),
                fields: service_fields(tx, adapter, Some(entry)),
                submit: tx.t("shell.save"),
                error: None,
            });
        }
    }
    screen(tx, Module::Services, Some(SettingsPart::Services), blocks)
}

/// A network service, as the Network part lists it.
pub struct NetworkService {
    /// Its id.
    pub id: String,
    /// Its name.
    pub name: String,
    /// What it is: a DNS filter, a way in, a firewall.
    pub capability: Capability,
}

/// The DNS servers and names compared, their forms, and the network
/// services.
#[must_use]
pub fn network(
    tx: &Texts<'_>,
    basis: &Basis<'_>,
    network: &paapeos_core::config::Network,
    services: &[NetworkService],
) -> Screen {
    let mut blocks = header(tx, basis);
    let may = may_change(tx, basis);
    let version = basis.current.version;
    let resolvers_note = Some(origin_text(tx, basis, "network.resolvers"));
    if network.resolvers.is_empty() {
        blocks.push(tx.empty(tx.t("settings.resolvers")));
    } else {
        blocks.push(Block::Table {
            title: tx.t("settings.resolvers"),
            note: resolvers_note,
            columns: vec![
                Column::text(tx.t("settings.name")),
                Column::text(tx.t("settings.address")),
            ],
            rows: network
                .resolvers
                .iter()
                .map(|r| vec![Cell::text(r.name.clone()), Cell::code(r.address.clone())])
                .collect(),
        });
    }
    blocks.push(Block::Table {
        title: tx.t("settings.names"),
        note: Some(origin_text(tx, basis, "network.names")),
        columns: vec![Column::text(tx.t("settings.name"))],
        rows: network
            .names
            .iter()
            .map(|n| vec![Cell::code(n.clone())])
            .collect(),
    });
    if may {
        let lines: Vec<String> = network
            .resolvers
            .iter()
            .map(|r| format!("{} {}", r.name, r.address))
            .collect();
        blocks.push(Block::Form {
            title: tx.t("settings.change_resolvers"),
            note: Some(tx.t("settings.resolvers_note")),
            command: call(SETTINGS_NETWORK, version, json!({})),
            fields: vec![
                Field {
                    value: lines.join("\n"),
                    required: true,
                    ..Field::new("resolvers", tx.t("settings.resolvers"), FieldKind::Lines)
                },
                test_or_save(tx),
            ],
            submit: tx.t("shell.confirm"),
            error: None,
        });
        blocks.push(Block::Form {
            title: tx.t("settings.change_names"),
            note: None,
            command: call(SETTINGS_NETWORK, version, json!({})),
            fields: vec![
                Field {
                    value: network.names.join("\n"),
                    required: true,
                    ..Field::new("names", tx.t("settings.names"), FieldKind::Lines)
                },
                test_or_save(tx),
            ],
            submit: tx.t("shell.confirm"),
            error: None,
        });
    }
    let on = |is: bool| tx.t(if is { "settings.on" } else { "settings.off" });
    blocks.push(Block::Table {
        title: tx.t("settings.measure"),
        note: Some(tx.t("settings.measure_note")),
        columns: vec![
            Column::text(tx.t("settings.name")),
            Column::text(tx.t("settings.value_now")),
            Column::text(tx.t("settings.origin")),
        ],
        rows: vec![vec![
            Cell::text(tx.t("settings.measure")),
            Cell::text(on(network.measure)),
            Cell::text(origin_text(tx, basis, "network.measure")),
        ]],
    });
    if may {
        let choice = |is: bool| Choice::new(is.to_string(), on(is));
        blocks.push(Block::Form {
            title: tx.t("settings.change_measure"),
            note: None,
            command: call(SETTINGS_NETWORK, version, json!({})),
            fields: vec![
                Field {
                    value: network.measure.to_string(),
                    required: true,
                    ..Field::new(
                        "measure",
                        tx.t("settings.measure"),
                        FieldKind::Choice {
                            options: vec![choice(true), choice(false)],
                        },
                    )
                },
                test_or_save(tx),
            ],
            submit: tx.t("shell.confirm"),
            error: None,
        });
    }
    if !services.is_empty() {
        blocks.push(Block::Table {
            title: tx.t("settings.network_services"),
            note: None,
            columns: vec![
                Column::text(tx.t("settings.name")),
                Column::text(tx.t("settings.kind")),
            ],
            rows: services
                .iter()
                .map(|service| {
                    let target = match service.capability {
                        Capability::DnsFilter => Target::NetworkFilter {
                            source: service.id.clone(),
                        },
                        Capability::Access => Target::NetworkAccess {
                            source: service.id.clone(),
                        },
                        _ => Target::NetworkFirewall {
                            source: service.id.clone(),
                        },
                    };
                    vec![
                        Cell::Open {
                            text: service.name.clone(),
                            target,
                        },
                        Cell::text(tx.capability(service.capability)),
                    ]
                })
                .collect(),
        });
    }
    blocks.push(Block::Table {
        title: tx.t("settings.file_only"),
        note: Some(tx.t("settings.network_file_only")),
        columns: vec![
            Column::text(tx.t("settings.key")),
            Column::text(tx.t("settings.value_now")),
        ],
        rows: vec![
            vec![
                Cell::code("network.remote_access"),
                Cell::code(network.remote_access.to_string()),
            ],
            vec![
                Cell::code("network.query_log"),
                Cell::code(network.query_log.to_string()),
            ],
        ],
    });
    blocks.extend(changed_here(tx, basis, &["network."]));
    screen(tx, Module::Network, Some(SettingsPart::Network), blocks)
}

/// A certificate as the Certificates part shows it.
pub struct CertificateRow {
    /// The host and port, or the file.
    pub what: String,
    /// Which service or setting it belongs to.
    pub of: String,
    /// When it ends, in unix seconds.
    pub not_after: Option<u64>,
    /// What went wrong reading it.
    pub error: Option<String>,
    /// Whether this server trusts it.
    pub trusted: Option<bool>,
}

fn certificate_rows(tx: &Texts<'_>, rows: &[CertificateRow], now: u64) -> Vec<Vec<Cell>> {
    rows.iter()
        .map(|row| {
            let state = match (row.not_after, &row.error) {
                (_, Some(error)) => Cell::Warning {
                    text: error.clone(),
                },
                (Some(end), None) if end <= now => Cell::Status {
                    health: Health::Down,
                    label: tx.t("settings.cert_expired"),
                },
                (Some(end), None) if end <= now + 30 * 86_400 => Cell::Status {
                    health: Health::Degraded,
                    label: tx.t("settings.cert_soon"),
                },
                (Some(_), None) if row.trusted == Some(false) => Cell::Status {
                    health: Health::Degraded,
                    label: tx.t("settings.cert_untrusted"),
                },
                (Some(_), None) => Cell::Status {
                    health: Health::Up,
                    label: tx.t("settings.cert_valid"),
                },
                (None, None) => Cell::Empty,
            };
            vec![
                Cell::code(row.what.clone()),
                Cell::text(row.of.clone()),
                row.not_after.map_or(Cell::Empty, |at| {
                    Cell::text(format::timestamp(&time::rfc3339(at)))
                }),
                state,
            ]
        })
        .collect()
}

/// The certificates watched, each with its end, and the extra certificate
/// authorities in use. Read only: both come from the file and the
/// services.
#[must_use]
pub fn certificates(
    tx: &Texts<'_>,
    basis: &Basis<'_>,
    hosts: &[CertificateRow],
    authorities: &[CertificateRow],
) -> Screen {
    let mut blocks = header(tx, basis);
    let now = time::now_unix();
    let columns = || {
        vec![
            Column::text(tx.t("settings.cert_what")),
            Column::text(tx.t("settings.cert_of")),
            Column::text(tx.t("settings.cert_ends")),
            Column::text(tx.t("settings.state")),
        ]
    };
    if hosts.is_empty() {
        blocks.push(tx.note(
            tx.t("settings.cert_hosts"),
            Tone::Empty,
            "settings.cert_none",
        ));
    } else {
        blocks.push(Block::Table {
            title: tx.t("settings.cert_hosts"),
            note: Some(tx.t("settings.cert_hosts_note")),
            columns: columns(),
            rows: certificate_rows(tx, hosts, now),
        });
    }
    if authorities.is_empty() {
        blocks.push(Block::Notice {
            title: tx.t("settings.cert_authorities"),
            tone: Tone::Empty,
            text: tx.t("settings.cert_no_authorities"),
            detail: None,
            code: Some("[http]\nextra_ca_files = [\"/etc/paapeos/ca.pem\"]".into()),
        });
    } else {
        blocks.push(Block::Table {
            title: tx.t("settings.cert_authorities"),
            note: Some(tx.t("settings.cert_authorities_note")),
            columns: columns(),
            rows: certificate_rows(tx, authorities, now),
        });
    }
    screen(
        tx,
        Module::Network,
        Some(SettingsPart::Certificates),
        blocks,
    )
}

/// One section as the Interface part lists it.
pub struct SectionRow {
    /// Its id.
    pub id: String,
    /// Its name in the reader's language.
    pub name: String,
    /// Its place now.
    pub order: u32,
    /// Left out of the navigation.
    pub hidden: bool,
}

/// What every interface starts from, and the sections' order and
/// visibility.
#[must_use]
pub fn interface(
    tx: &Texts<'_>,
    basis: &Basis<'_>,
    lang: Lang,
    theme: &str,
    shell: bool,
    sections: &[SectionRow],
) -> Screen {
    let mut blocks = header(tx, basis);
    let may = may_change(tx, basis);
    let version = basis.current.version;
    let on_off = |on: bool| tx.t(if on { "settings.on" } else { "settings.off" });
    blocks.push(Block::Table {
        title: tx.t("settings.defaults"),
        note: Some(tx.t("settings.defaults_note")),
        columns: vec![
            Column::text(String::new()),
            Column::text(tx.t("settings.value_now")),
            Column::text(tx.t("settings.origin")),
        ],
        rows: vec![
            vec![
                Cell::text(tx.t("settings.default_lang")),
                Cell::text(tx.t(&format!("settings.lang.{}", lang.code()))),
                Cell::text(origin_text(tx, basis, "server.default_lang")),
            ],
            vec![
                Cell::text(tx.t("settings.theme")),
                Cell::code(theme.to_string()),
                Cell::text(origin_text(tx, basis, "interface.theme")),
            ],
            vec![
                Cell::text(tx.t("settings.shell")),
                Cell::text(on_off(shell)),
                Cell::text(origin_text(tx, basis, "server.shell")),
            ],
        ],
    });
    if may {
        let keep = || Choice::new("", tx.t("settings.keep"));
        let mut themes = vec![keep(), Choice::new("auto", tx.t("settings.theme_auto"))];
        themes.extend(
            paapeos_core::shell::theme::BUILT_IN_IDS
                .iter()
                .map(|id| Choice::new(*id, *id)),
        );
        blocks.push(Block::Form {
            title: tx.t("settings.change_defaults"),
            note: None,
            command: call(SETTINGS_INTERFACE, version, json!({})),
            fields: vec![
                Field::new(
                    "default_lang",
                    tx.t("settings.default_lang"),
                    FieldKind::Choice {
                        options: std::iter::once(keep())
                            .chain(Lang::ALL.iter().map(|l| {
                                Choice::new(l.code(), tx.t(&format!("settings.lang.{}", l.code())))
                            }))
                            .collect(),
                    },
                ),
                Field {
                    hint: Some(tx.t("settings.theme_default_hint").to_string()),
                    ..Field::new(
                        "theme",
                        tx.t("settings.theme"),
                        FieldKind::Choice { options: themes },
                    )
                },
                Field::new(
                    "shell",
                    tx.t("settings.shell"),
                    FieldKind::Choice {
                        options: vec![
                            keep(),
                            Choice::new("true", tx.t("settings.on")),
                            Choice::new("false", tx.t("settings.off")),
                        ],
                    },
                ),
                test_or_save(tx),
            ],
            submit: tx.t("shell.confirm"),
            error: None,
        });
    }
    let order_of: BTreeMap<&str, u32> = sections.iter().map(|s| (s.id.as_str(), s.order)).collect();
    let rows = sections
        .iter()
        .enumerate()
        .map(|(index, section)| {
            let mut row = vec![
                Cell::text(section.name.clone()),
                Cell::text(if section.hidden { tx.t("settings.hidden") } else { tx.t("settings.shown") }),
                Cell::text(origin_text(tx, basis, &format!("interface.sections.{}", section.id))),
            ];
            if may {
                let layout = |id: &str, field: &str, value: Value| json!({ "sections": { id: { field: value } } });
                row.push(if section.hidden {
                    button(tx.t("settings.show"), call(SETTINGS_INTERFACE, version, layout(&section.id, "hidden", json!(false))))
                } else if section.id == "overview" {
                    Cell::Empty
                } else {
                    button(tx.t("settings.hide"), call(SETTINGS_INTERFACE, version, layout(&section.id, "hidden", json!(true))))
                });
                // Up and down swap the places of two neighbours.
                for (label, neighbour) in [
                    ("settings.up", index.checked_sub(1)),
                    ("settings.down", Some(index + 1).filter(|i| *i < sections.len())),
                ] {
                    row.push(match neighbour.map(|i| &sections[i]) {
                        Some(other) => {
                            let (mine, theirs) = (order_of[section.id.as_str()], order_of[other.id.as_str()]);
                            let (mine, theirs) = if mine == theirs {
                                if label == "settings.up" { (theirs.saturating_sub(1), theirs) } else { (theirs + 1, theirs) }
                            } else {
                                (theirs, mine)
                            };
                            button(
                                tx.t(label),
                                call(
                                    SETTINGS_INTERFACE,
                                    version,
                                    json!({ "sections": { section.id.clone(): { "order": mine }, other.id.clone(): { "order": theirs } } }),
                                ),
                            )
                        }
                        None => Cell::Empty,
                    });
                }
            }
            row
        })
        .collect();
    let mut columns = vec![
        Column::text(tx.t("settings.name")),
        Column::text(tx.t("settings.state")),
        Column::text(tx.t("settings.origin")),
    ];
    if may {
        columns.extend([
            Column::text(String::new()),
            Column::text(String::new()),
            Column::text(String::new()),
        ]);
    }
    blocks.push(Block::Table {
        title: tx.t("settings.sections"),
        note: Some(tx.t("settings.sections_note")),
        columns,
        rows,
    });
    blocks.extend(changed_here(tx, basis, &["server.", "interface."]));
    screen(tx, Module::Overview, Some(SettingsPart::Interface), blocks)
}

/// `text` with its first letter in upper case.
fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// Splits `rest` into its name and a known field after a dot, when one is
/// there. Person names and some ids may hold dots themselves.
fn split_field<'a>(rest: &'a str, fields: &[&str]) -> (&'a str, Option<&'a str>) {
    if let Some((base, field)) = rest.rsplit_once('.') {
        if fields.contains(&field) {
            return (base, Some(field));
        }
    }
    (rest, None)
}

/// A service key's name, from the revision, then the running settings, then
/// the file; the id gives it a name people read when nothing else does.
fn service_named(basis: &Basis<'_>, version: &Version, id: &str) -> String {
    let entry = version
        .overlay
        .services
        .get(id)
        .and_then(|change| change.entry.clone())
        .or_else(|| crate::settings::service_in(basis.merged, id))
        .or_else(|| crate::settings::service_in(basis.file, id));
    match entry {
        Some(entry) => entry.display_name().to_string(),
        None => capitalized(id),
    }
}

/// A person key's name, from the revision, then the running roster, then the
/// file; the name gives it a name people read when nothing else does.
fn person_named(basis: &Basis<'_>, version: &Version, name: &str) -> String {
    if let Some(display) = version
        .overlay
        .people
        .get(name)
        .and_then(|change| change.display.as_deref())
    {
        return display.to_string();
    }
    for table in [basis.merged, basis.file] {
        if let Ok(roster) = paapeos_core::roster::Roster::from_table(table) {
            if let Some(person) = roster.get(name) {
                return person.shown().to_string();
            }
        }
    }
    capitalized(name)
}

fn scalar_word(tx: &Texts<'_>, key: &str) -> Option<String> {
    Some(match key {
        "network.resolvers" => tx.t("settings.resolvers"),
        "network.names" => tx.t("settings.names"),
        "network.measure" => tx.t("settings.measure"),
        "server.default_lang" => tx.t("settings.default_lang"),
        "server.shell" => tx.t("settings.shell"),
        "interface.theme" => tx.t("settings.history.interface"),
        "comms.routes" => tx.t("settings.comms.routes"),
        _ => return None,
    })
}

fn person_field_word(tx: &Texts<'_>, field: &str) -> Option<String> {
    Some(match field {
        "role" => tx.t("settings.changed.role"),
        "display" => tx.t("settings.changed.display"),
        "sees" => tx.t("settings.changed.sees"),
        "accounts" => tx.t("settings.changed.accounts"),
        "removed" => tx.t("settings.changed.removed"),
        _ => return None,
    })
}

fn service_field_word(tx: &Texts<'_>, version: &Version, id: &str, field: &str) -> Option<String> {
    Some(match field {
        "disabled" => {
            let disabled = version
                .overlay
                .services
                .get(id)
                .is_some_and(|change| change.disabled);
            tx.t(if disabled {
                "settings.changed.disabled"
            } else {
                "settings.changed.enabled"
            })
        }
        "name" => tx.t("settings.name"),
        "url" => tx.t("settings.address"),
        "token_file" => tx.t("settings.token_file"),
        "runs_on" => tx.t("settings.runs_on"),
        "category" => tx.t("settings.category"),
        "place" => tx.t("settings.place"),
        "health_path" => tx.t("settings.health_path"),
        "options" => tx.t("settings.options"),
        "adapter" => tx.t("settings.adapter"),
        "id" => tx.t("settings.id"),
        _ => return None,
    })
}

fn section_field_word(tx: &Texts<'_>, version: &Version, id: &str, field: &str) -> Option<String> {
    Some(match field {
        "order" => tx.t("settings.changed.order"),
        "hidden" => {
            let hidden = version
                .overlay
                .sections
                .get(id)
                .and_then(|layout| layout.hidden)
                .unwrap_or(false);
            tx.t(if hidden {
                "settings.changed.hidden"
            } else {
                "settings.changed.shown"
            })
        }
        _ => return None,
    })
}

fn person_inner(
    tx: &Texts<'_>,
    now: Option<&PersonChange>,
    before: Option<&PersonChange>,
) -> Vec<String> {
    let now = now.cloned().unwrap_or_default();
    let before = before.cloned().unwrap_or_default();
    let mut inner = Vec::new();
    if now.removed && !before.removed {
        inner.push(tx.t("settings.changed.removed"));
        return inner;
    }
    if now.role != before.role && now.role.is_some() {
        inner.push(tx.t("settings.changed.role"));
    }
    if now.display != before.display && now.display.is_some() && before.display.is_some() {
        inner.push(tx.t("settings.changed.display"));
    }
    if now.sees != before.sees && now.sees.is_some() && before.sees.is_some() {
        inner.push(tx.t("settings.changed.sees"));
    }
    if now.accounts != before.accounts && now.accounts.is_some() && before.accounts.is_some() {
        inner.push(tx.t("settings.changed.accounts"));
    }
    inner
}

fn service_inner(
    tx: &Texts<'_>,
    now: Option<&ServiceChange>,
    before: Option<&ServiceChange>,
) -> Vec<String> {
    let now = now.cloned().unwrap_or_default();
    let before = before.cloned().unwrap_or_default();
    let mut inner = Vec::new();
    if now.disabled != before.disabled {
        inner.push(tx.t(if now.disabled {
            "settings.changed.disabled"
        } else {
            "settings.changed.enabled"
        }));
    }
    inner
}

fn section_inner(
    tx: &Texts<'_>,
    now: Option<&SectionLayout>,
    before: Option<&SectionLayout>,
) -> Vec<String> {
    let now = now.copied().unwrap_or_default();
    let before = before.copied().unwrap_or_default();
    let mut inner = Vec::new();
    if now.order != before.order && now.order.is_some() {
        inner.push(tx.t("settings.changed.order"));
    }
    if now.hidden != before.hidden && now.hidden.is_some() {
        inner.push(tx.t(if now.hidden == Some(true) {
            "settings.changed.hidden"
        } else {
            "settings.changed.shown"
        }));
    }
    inner
}

fn joined_words(base: String, inner: Vec<String>) -> String {
    if inner.is_empty() {
        base
    } else {
        format!("{base} · {}", inner.join(" · "))
    }
}

/// One changed key as people read it: what kind of thing it is and its name,
/// then what changed inside it, in the reader's language. A key this build
/// does not know keeps its internal name.
fn changed_words(
    tx: &Texts<'_>,
    basis: &Basis<'_>,
    version: &Version,
    before: &Overlay,
    key: &str,
) -> String {
    if let Some(word) = scalar_word(tx, key) {
        return word;
    }
    if let Some(rest) = key.strip_prefix("people.") {
        let (name, field) = split_field(rest, &["role", "display", "sees", "accounts", "removed"]);
        if name.is_empty() {
            return key.to_string();
        }
        let base = format!(
            "{} {}",
            tx.t("settings.history.person"),
            person_named(basis, version, name)
        );
        let inner = match field {
            Some(field) => person_field_word(tx, field).map_or_else(Vec::new, |word| vec![word]),
            None => person_inner(
                tx,
                version.overlay.people.get(name),
                before.people.get(name),
            ),
        };
        return joined_words(base, inner);
    }
    if let Some(rest) = key.strip_prefix("services.") {
        let (id, field) = split_field(
            rest,
            &[
                "disabled",
                "name",
                "url",
                "token_file",
                "runs_on",
                "category",
                "place",
                "health_path",
                "options",
                "adapter",
                "id",
            ],
        );
        if id.is_empty() {
            return key.to_string();
        }
        let base = format!(
            "{} {}",
            tx.t("settings.history.service"),
            service_named(basis, version, id)
        );
        let inner = match field {
            Some(field) => {
                service_field_word(tx, version, id, field).map_or_else(Vec::new, |word| vec![word])
            }
            None => service_inner(
                tx,
                version.overlay.services.get(id),
                before.services.get(id),
            ),
        };
        return joined_words(base, inner);
    }
    if let Some(rest) = key.strip_prefix("interface.sections.") {
        let (id, field) = split_field(rest, &["order", "hidden"]);
        if id.is_empty() {
            return key.to_string();
        }
        let base = format!("{} {}", tx.t("settings.history.interface"), capitalized(id));
        let inner = match field {
            Some(field) => {
                section_field_word(tx, version, id, field).map_or_else(Vec::new, |word| vec![word])
            }
            None => section_inner(
                tx,
                version.overlay.sections.get(id),
                before.sections.get(id),
            ),
        };
        return joined_words(base, inner);
    }
    if let Some(rest) = key.strip_prefix("access.") {
        let Some((kind, id)) = rest.split_once('.') else {
            return key.to_string();
        };
        let name = match kind {
            "services" => format!(
                "{} {}",
                tx.t("settings.history.service"),
                service_named(basis, version, id)
            ),
            "apps" => format!("{} {}", tx.t("settings.history.app"), capitalized(id)),
            "links" => format!("{} {}", tx.t("settings.history.link"), capitalized(id)),
            "televisions" => format!(
                "{} {}",
                tx.t("settings.history.television"),
                capitalized(id)
            ),
            _ => return key.to_string(),
        };
        return format!("{} {name}", tx.t("settings.history.access"));
    }
    key.to_string()
}

/// The versions saved, newest first, each with a way back to it.
#[must_use]
pub fn history(tx: &Texts<'_>, basis: &Basis<'_>, versions: &[Version]) -> Screen {
    let mut blocks = header(tx, basis);
    let may = may_change(tx, basis);
    let roster = reads_roster(tx);
    if versions.is_empty() {
        blocks.push(tx.note(String::new(), Tone::Empty, "settings.history_none"));
    }
    let empty = Overlay::default();
    let pattern = tx.t("notices.at");
    // A day at a time, the newest first: who, what and when.
    let mut days: Vec<(String, Vec<Card>)> = Vec::new();
    for (index, version) in versions.iter().enumerate() {
        let before = versions
            .get(index + 1)
            .map_or(&empty, |older| &older.overlay);
        let what: Vec<String> = version
            .keys
            .iter()
            .filter(|key| roster || !names_people(key))
            .map(|key| changed_words(tx, basis, version, before, key))
            .collect();
        let number = format!("{} {}", tx.t("settings.version"), version.version);
        let current = version.version == basis.current.version;
        let command = (may && !current).then(|| {
            let mut undone: Vec<String> = Vec::new();
            let mut seen: Vec<&str> = Vec::new();
            for newer in &versions[..index] {
                for key in newer.keys.iter().filter(|key| roster || !names_people(key)) {
                    if !seen.contains(&key.as_str()) {
                        seen.push(key.as_str());
                        undone.push(changed_words(tx, basis, newer, &empty, key));
                    }
                }
            }
            let name = version.version.to_string();
            let question = if undone.is_empty() {
                tx.t("settings.ask_restore").replace("{name}", &name)
            } else {
                tx.t("settings.ask_restore_list")
                    .replace("{name}", &name)
                    .replace("{keys}", &undone.join(", "))
            };
            CardCommand {
                label: tx.t("settings.restore"),
                command: call(
                    SETTINGS_RESTORE,
                    basis.current.version,
                    json!({ "to": version.version }),
                )
                .confirmed(question),
            }
        });
        let at = time::rfc3339(version.at);
        let stamp = format::timestamp(&at);
        let date = stamp.get(..10).unwrap_or(&stamp).to_string();
        let card = Card {
            title: if what.is_empty() {
                number.clone()
            } else {
                what.join(", ")
            },
            subtitle: Some(version.by.clone()),
            status: current.then(|| Status {
                health: Health::Up,
                label: tx.t("settings.current"),
            }),
            // The mark of the current one is a dot in a list of news: its
            // word stands here too.
            footer: match (what.is_empty(), current) {
                (true, false) => None,
                (true, true) => Some(tx.t("settings.current")),
                (false, false) => Some(number),
                (false, true) => Some(format!("{number} · {}", tx.t("settings.current"))),
            },
            since: Some(Since {
                text: pattern.replace("{at}", &stamp),
                pattern: pattern.clone(),
                at,
            }),
            command,
            ..Card::default()
        };
        match days.last_mut() {
            Some((day, cards)) if *day == date => cards.push(card),
            _ => days.push((date, vec![card])),
        }
    }
    for (date, cards) in days {
        blocks.push(Block::Cards {
            title: format::day(tx.lang, &date).unwrap_or(date),
            style: CardStyle::News,
            cards,
        });
    }
    screen(tx, Module::Overview, Some(SettingsPart::History), blocks)
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::model::{Principal, Role};
    use paapeos_core::presentation::i18n::I18n;
    use paapeos_core::service::TokenUse;

    fn with<R>(role: Role, run: impl FnOnce(&Texts) -> R) -> R {
        let i18n = I18n::load().unwrap();
        let caller = Principal {
            name: "someone".into(),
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

    #[test]
    fn a_part_names_its_section_once() {
        let i18n = I18n::load().unwrap();
        let caller = Principal {
            name: "someone".into(),
            role: Role::Operator,
        };
        for (lang, app, part) in [
            (Lang::En, "Settings", "People"),
            (Lang::Pt, "Ajustes", "Pessoas"),
        ] {
            let tx = Texts {
                i18n: &i18n,
                lang,
                site: "Lab",
                adapters: &[],
                caller: Some(&caller),
                asker: &paapeos_core::people::NOBODY,
            };
            let index = screen(&tx, Module::Overview, None, Vec::new());
            assert_eq!(index.title, app);
            let people = screen(
                &tx,
                Module::Overview,
                Some(SettingsPart::People),
                Vec::new(),
            );
            assert_eq!(people.title, part);
            assert!(!people.title.contains(" · "));
        }
    }

    fn plex() -> AdapterInfo {
        AdapterInfo {
            name: "plex".into(),
            summary: "Media".into(),
            capabilities: vec![Capability::Media],
            needs_url: true,
            options: vec!["ca_file".into(), "library".into()],
            token: TokenUse::Required,
            accounts: Default::default(),
        }
    }

    fn films() -> ServiceRow {
        let mut entry = ServiceEntry {
            id: "films".into(),
            adapter: "plex".into(),
            url: Some("http://192.0.2.20:32400".into()),
            token_file: Some("/etc/paapeos/plex.token".into()),
            ..ServiceEntry::default()
        };
        entry.options.insert(
            "ca_file".into(),
            toml::Value::String("/etc/paapeos/ca.pem".into()),
        );
        entry
            .options
            .insert("library".into(), toml::Value::String("Films".into()));
        ServiceRow {
            entry,
            health: Some(Health::Up),
            found: Found::default(),
        }
    }

    fn forms(screen: &Screen) -> Vec<&Block> {
        screen
            .blocks
            .iter()
            .filter(|block| matches!(block, Block::Form { .. }))
            .collect()
    }

    fn buttons(screen: &Screen) -> usize {
        let json = serde_json::to_string(screen).unwrap();
        json.matches("\"type\":\"command\"").count()
    }

    #[test]
    fn a_service_without_pictures_is_told_with_the_setting_that_turns_them_on() {
        let told = |adapter: &str| {
            let entry = ServiceEntry {
                id: "asks".into(),
                name: Some("Requests".into()),
                adapter: adapter.into(),
                ..ServiceEntry::default()
            };
            match with(Role::Operator, |tx| without_pictures(tx, &entry)) {
                Block::Notice { text, .. } => text,
                other => panic!("{other:?}"),
            }
        };
        let known = told("seerr");
        assert!(known.starts_with("Requests serves no pictures. "));
        assert!(known.contains("\"Enable Image Caching\""), "{known}");
        // Of a program whose setting nobody wrote down, only what is known.
        assert_eq!(told("plex"), "Requests serves no pictures.");
    }

    /// What is written and what is found may differ: that is said in the list,
    /// once, and only of a service that it is true of.
    #[test]
    fn a_service_found_on_another_machine_is_listed_once() {
        let file = toml::Table::new();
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
        let differ = |rows: &[ServiceRow]| -> Vec<Vec<Cell>> {
            let screen = with(Role::Operator, |tx| services(tx, &basis, rows, &[]));
            let lists = screen.blocks.into_iter().filter_map(|block| match block {
                Block::Table { title, rows, .. } if title == "Found on another machine" => {
                    Some(rows)
                }
                _ => None,
            });
            lists.flatten().collect()
        };
        assert!(differ(&[films()]).is_empty());
        let mut moved = films();
        moved.found.machines = vec!["rack-2".into()];
        moved.found.declared = Some("rack-1".into());
        let told = differ(&[films(), moved]);
        assert_eq!(told.len(), 1);
        assert_eq!(told[0][1..], [Cell::text("rack-1"), Cell::text("rack-2")]);
    }

    #[test]
    fn a_credential_file_is_never_filled_in_and_every_change_carries_the_version() {
        let file = toml::Table::new();
        let current = Version {
            version: 7,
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
        let screen = with(Role::Operator, |tx| {
            service(tx, &basis, &films(), Some(&plex()), true)
        });
        let [Block::Form {
            fields, command, ..
        }] = forms(&screen)[..]
        else {
            panic!("one form: {screen:?}");
        };
        let value = |name: &str| {
            fields
                .iter()
                .find(|field| field.name == name)
                .map(|field| field.value.clone())
        };
        assert_eq!(value("token_file").as_deref(), Some(""));
        assert_eq!(value("options.ca_file").as_deref(), Some(""));
        assert_eq!(value("options.library").as_deref(), Some("Films"));
        assert_eq!(value("url").as_deref(), Some("http://192.0.2.20:32400"));
        let Command::Call {
            action, arguments, ..
        } = command
        else {
            panic!("{command:?}");
        };
        assert_eq!(action, SETTINGS_SERVICE);
        assert_eq!(arguments["version"], json!(7));
        // The details name the files, never what they hold.
        let text = serde_json::to_string(&screen).unwrap();
        assert!(text.contains("/etc/paapeos/plex.token"));
    }

    #[test]
    fn a_viewer_reads_and_gets_no_form_nor_button() {
        let file: toml::Table = toml::from_str("[server]\ndefault_lang = \"es\"\n").unwrap();
        let current = Version {
            version: 2,
            overlay: Overlay {
                default_lang: Some("pt".into()),
                ..Overlay::default()
            },
            ..Version::empty()
        };
        let merged = paapeos_core::settings::merge(&file, &current.overlay).unwrap();
        let basis = Basis {
            file: &file,
            merged: &merged,
            current: &current,
            ignored: None,
            enabled: true,
            left_out: &[],
            named: &[],
        };
        let sections = [SectionRow {
            id: "media".into(),
            name: "Media".into(),
            order: 30,
            hidden: false,
        }];
        for role in [Role::Viewer, Role::Operator] {
            let screen = with(role, |tx| {
                interface(tx, &basis, Lang::Pt, "auto", false, &sections)
            });
            let text = serde_json::to_string(&screen).unwrap();
            assert!(text.contains("changed here, over the file"), "{text}");
            if role == Role::Viewer {
                assert!(forms(&screen).is_empty());
                assert_eq!(buttons(&screen), 0);
            } else {
                assert_eq!(forms(&screen).len(), 1);
                // Hide, and back to the file's value.
                assert!(buttons(&screen) >= 2);
            }
        }
        // Changes off in the file: even an operator only reads.
        let closed = Basis {
            enabled: false,
            ..basis
        };
        let screen = with(Role::Operator, |tx| {
            interface(tx, &closed, Lang::Pt, "auto", false, &sections)
        });
        assert!(forms(&screen).is_empty());
        assert_eq!(buttons(&screen), 0);
    }

    #[test]
    fn an_overlay_that_is_not_applied_says_why() {
        let file = toml::Table::new();
        let current = Version::empty();
        let basis = Basis {
            file: &file,
            merged: &file,
            current: &current,
            ignored: Some("services.metrics: no [[services]] entry of the file has this id"),
            enabled: true,
            left_out: &[],
            named: &[],
        };
        let screen = with(Role::Viewer, |tx| index(tx, &basis));
        let Block::Notice { tone, detail, .. } = &screen.blocks[0] else {
            panic!("{screen:?}");
        };
        assert_eq!(*tone, Tone::Failed);
        assert!(detail.as_deref().unwrap().contains("services.metrics"));
    }

    fn in_lang<R>(lang: Lang, run: impl FnOnce(&Texts) -> R) -> R {
        let i18n = I18n::load().unwrap();
        run(&Texts {
            i18n: &i18n,
            lang,
            site: "Lab",
            adapters: &[],
            caller: None,
            asker: &paapeos_core::people::NOBODY,
        })
    }

    #[test]
    fn a_change_is_named_by_kind_and_name_and_what_changed_inside_it() {
        let file: toml::Table = toml::from_str(
            "[[services]]\nid = \"sonarr\"\nadapter = \"sonarr\"\nname = \"Sonarr\"\n",
        )
        .unwrap();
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
        let mut overlay = Overlay::default();
        overlay.people.insert(
            "paape".into(),
            PersonChange {
                display: Some("Paape".into()),
                role: Some(Role::Operator),
                ..Default::default()
            },
        );
        overlay.services.insert(
            "sonarr".into(),
            ServiceChange {
                entry: Some(ServiceEntry {
                    id: "sonarr".into(),
                    adapter: "sonarr".into(),
                    name: Some("Sonarr".into()),
                    ..Default::default()
                }),
                disabled: false,
            },
        );
        let version = Version {
            overlay,
            ..Version::empty()
        };
        let before = Overlay::default();
        let words =
            |lang, key| in_lang(lang, |tx| changed_words(tx, &basis, &version, &before, key));
        assert_eq!(words(Lang::Pt, "people.paape"), "Pessoa Paape · função");
        assert_eq!(words(Lang::Pt, "services.sonarr"), "Serviço Sonarr");
        assert_eq!(words(Lang::Pt, "interface.theme"), "Aparência");
        assert_eq!(
            words(Lang::Pt, "people.paape.role"),
            "Pessoa Paape · função"
        );
        assert_eq!(words(Lang::En, "people.paape"), "Person Paape · role");
        assert_eq!(words(Lang::Es, "services.sonarr"), "Servicio Sonarr");
        assert_eq!(words(Lang::Pt, "mystery.thing"), "mystery.thing");
    }

    #[test]
    fn history_writes_when_and_changed_and_asks_with_what_will_be_undone() {
        let file = toml::Table::new();
        let at = time::unix("2026-12-25T23:54:52Z").unwrap();
        let older = Version {
            version: 1,
            at,
            by: "ops".into(),
            keys: vec!["services.sonarr".into()],
            overlay: Overlay::default(),
        };
        let newer = Version {
            version: 2,
            at,
            by: "ops".into(),
            keys: vec!["interface.theme".into()],
            overlay: Overlay::default(),
        };
        let current = newer.clone();
        let versions = vec![newer, older];
        let basis = Basis {
            file: &file,
            merged: &file,
            current: &current,
            ignored: None,
            enabled: true,
            left_out: &[],
            named: &[],
        };
        with(Role::Operator, |tx| {
            let screen = history(tx, &basis, &versions);
            let text = serde_json::to_string(&screen).unwrap();
            assert!(text.contains("2026-12-25 23:54 UTC"), "{text}");
            // The instant is there once a version, for the reader's hour, and
            // in no text that is read.
            let instant = "\"at\":\"2026-12-25T23:54:52Z\"";
            assert_eq!(text.matches(instant).count(), 2, "{text}");
            let read = text.replace(instant, "");
            assert!(!read.contains("2026-12-25T23:54:52Z"), "{text}");
            assert!(text.contains("Service Sonarr"), "{text}");
            assert!(text.contains("Appearance"), "{text}");
            assert!(text.contains("This undoes: Appearance"), "{text}");
        });
    }
}
