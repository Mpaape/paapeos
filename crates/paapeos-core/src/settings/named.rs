//! The users made in Settings whom the configuration file names.
//!
//! A name in the file means who had it when the file was written. Somebody
//! made in Settings under that name is another person (ADR 44, ADR 49), so
//! [`merge`](super::merge) takes the name out of what the file gives. That is
//! never silent: [`named_in_file`] lists each right the file gives by name
//! and that is not theirs, and [`give_named`] writes one in the settings,
//! when an administrator says so.

use super::{access_key, person_key, rule_in, service_key, table_mut, Overlay, ACCESS_KINDS};
use crate::access::{Grant, Level};
use crate::config::ServiceEntry;
use crate::roster::readers_lists;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// The options of a service that hold rights by name: a table whose keys are
/// names (ADR 93).
const RIGHTS: [&str; 2] = ["writers", "agents"];

/// One right the file gives by name to a user made in Settings, who does not
/// have it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct NamedInFile {
    /// The user.
    pub person: String,
    /// Where the file names them: `services.<id>`, `sections.<id>` or the key
    /// of an access rule.
    pub key: String,
    /// What the file says there, as one line.
    pub written: String,
}

impl std::fmt::Display for NamedInFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "[{}] names \"{}\" ({}), a user made in Settings: it gives them nothing. Give it in Settings, People, or take the name out of the file",
            self.key, self.person, self.written
        )
    }
}

/// Whether `grant`, as written, only keeps somebody out.
pub(super) fn keeps_out(grant: &toml::Value) -> bool {
    grant
        .clone()
        .try_into::<Grant>()
        .is_ok_and(|grant| grant.may == Level::None)
}

fn lists(options: &toml::Table, name: &str) -> bool {
    options
        .get("readers")
        .and_then(toml::Value::as_array)
        .is_some_and(|readers| readers.iter().any(|reader| reader.as_str() == Some(name)))
}

fn owned_by(options: &toml::Table, name: &str) -> bool {
    options.get("person").and_then(toml::Value::as_str) == Some(name)
}

/// The rights of `name` in the table `key` of `options`.
fn right<'t>(options: &'t toml::Table, key: &str, name: &str) -> Option<&'t toml::Value> {
    options.get(key)?.as_table()?.get(name)
}

/// Whether `options` say whose the account of a service is.
pub(super) fn holds_somebody(options: &toml::Table) -> bool {
    options.contains_key("person")
        || options
            .get("readers")
            .and_then(toml::Value::as_array)
            .is_some_and(|readers| !readers.is_empty())
}

/// Takes `name` out of the options of a service: its owner, its readers, and
/// what they and their programs may change there. An empty list stays, for
/// its adapter to judge.
pub fn unlink(options: &mut toml::Table, name: &str) {
    if owned_by(options, name) {
        options.remove("person");
    }
    if let Some(toml::Value::Array(readers)) = options.get_mut("readers") {
        readers.retain(|reader| reader.as_str() != Some(name));
    }
    leave_rights(options, name);
}

/// Takes from `name` what they and their programs may change in a service,
/// unless they still read it: such a right without reading is refused.
pub fn leave_rights(options: &mut toml::Table, name: &str) {
    if owned_by(options, name) || lists(options, name) {
        return;
    }
    for key in RIGHTS {
        if let Some(toml::Value::Table(rights)) = options.get_mut(key) {
            rights.remove(name);
        }
    }
}

/// The names in the roster of `merged` that are not the file's any more: of
/// who was made in Settings and, with `removed`, of who was taken out there.
fn not_of_the_file(merged: &toml::Table, removed: bool) -> BTreeSet<String> {
    let people = merged.get("people").and_then(toml::Value::as_table);
    people
        .into_iter()
        .flatten()
        .filter(|(_, entry)| {
            let gone = entry.get("removed").and_then(toml::Value::as_bool) == Some(true);
            let made = entry
                .get("generation")
                .and_then(toml::Value::as_integer)
                .is_some_and(|generation| generation != 0);
            if gone {
                removed
            } else {
                made
            }
        })
        .map(|(name, _)| name.clone())
        .collect()
}

fn services(table: &toml::Table) -> impl Iterator<Item = (&str, &toml::Value)> {
    table
        .get("services")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|entry| Some((entry.get("id")?.as_str()?, entry)))
}

fn service<'t>(table: &'t toml::Table, id: &str) -> Option<&'t toml::Value> {
    services(table).find_map(|(one, entry)| (one == id).then_some(entry))
}

fn options(entry: &toml::Value) -> Option<&toml::Table> {
    entry.get("options")?.as_table()
}

/// What the options of the file give `name` and those in force do not.
fn missing(file: &toml::Table, now: Option<&toml::Table>, name: &str) -> Vec<String> {
    let mut out = Vec::new();
    if owned_by(file, name) && !now.is_some_and(|now| owned_by(now, name)) {
        out.push("options.person".to_string());
    }
    if lists(file, name) && !now.is_some_and(|now| lists(now, name) || owned_by(now, name)) {
        out.push("options.readers".to_string());
    }
    for key in RIGHTS {
        if let Some(words) = right(file, key, name) {
            if now.is_none_or(|now| right(now, key, name).is_none()) {
                out.push(format!("options.{key} = {words}"));
            }
        }
    }
    out
}

/// The service `id` as `file` gives it to those who are there: without the
/// names that are not the file's any more in `merged`. What a change of a
/// service of the file starts from.
#[must_use]
pub fn file_service(file: &toml::Table, merged: &toml::Table, id: &str) -> Option<ServiceEntry> {
    let mut entry: ServiceEntry = service(file, id)?.clone().try_into().ok()?;
    for name in not_of_the_file(merged, true) {
        unlink(&mut entry.options, &name);
    }
    Some(entry)
}

/// The services by which the file opens applications, to a reverse proxy
/// (`[forward_auth]`) or by its sign-in (`[openid_provider]`).
fn of_applications(table: &toml::Table) -> BTreeSet<String> {
    [("forward_auth", "apps"), ("openid_provider", "clients")]
        .into_iter()
        .filter_map(|(section, list)| table.get(section)?.get(list)?.as_table())
        .flat_map(|list| list.values())
        .filter_map(|entry| Some(entry.get("service")?.as_str()?.to_string()))
        .collect()
}

/// Whether the file opens an application by the service `id`, which then
/// cannot be disabled in Settings.
#[must_use]
pub fn opens_an_application(file: &toml::Table, id: &str) -> bool {
    of_applications(file).contains(id)
}

/// Closes the applications that the file opens by a service which left with
/// the only people it named: it is not in `merged` any more, and without a
/// rule every reader would be let in. A service disabled on purpose is not
/// one of these.
pub(super) fn close_applications(
    file: &toml::Table,
    overlay: &Overlay,
    merged: &mut toml::Table,
) -> Result<(), String> {
    for id in of_applications(file) {
        let held = |entry: &toml::Value| options(entry).is_some_and(holds_somebody);
        let disabled = overlay.services.get(&id).is_some_and(|change| {
            let entry = change.entry.as_ref();
            change.disabled && entry.is_none_or(|entry| holds_somebody(&entry.options))
        });
        if disabled || service(merged, &id).is_some() || !service(file, &id).is_some_and(held) {
            continue;
        }
        table_mut(table_mut(merged, "access")?, "services")?
            .entry(id)
            .or_insert_with(|| toml::Value::Table(toml::Table::new()));
    }
    Ok(())
}

/// Every right `file` gives by name to a user made in Settings that they do
/// not have in `merged`, which is `file` with `overlay` over it: by user, then
/// by key. A service disabled in Settings is left out, and so is a grant of
/// `none`, which stays in force.
#[must_use]
pub fn named_in_file(
    file: &toml::Table,
    overlay: &Overlay,
    merged: &toml::Table,
) -> Vec<NamedInFile> {
    let mut found = Vec::new();
    let (in_file, now) = (readers_lists(file), readers_lists(merged));
    for person in not_of_the_file(merged, false) {
        let mut add = |key: String, written: String| {
            found.push(NamedInFile {
                person: person.clone(),
                key,
                written,
            });
        };
        for kind in ACCESS_KINDS {
            let rules = file
                .get("access")
                .and_then(|access| access.get(kind)?.as_table());
            for (id, rule) in rules.into_iter().flatten() {
                let grant = rule.get("people").and_then(|people| people.get(&person));
                let Some(grant) = grant.filter(|grant| !keeps_out(grant)) else {
                    continue;
                };
                let key = access_key(kind, id);
                let decided =
                    rule_in(merged, &key).is_some_and(|rule| rule.people.contains_key(&person));
                if !decided {
                    add(key, format!("people.{person} = {grant}"));
                }
            }
        }
        for (id, _) in &in_file {
            let names = |lists: &[(String, Vec<String>)]| {
                lists
                    .iter()
                    .any(|(one, readers)| one == id && readers.contains(&person))
            };
            if names(&in_file) && !names(&now) {
                add(format!("sections.{id}"), "readers.people".to_string());
            }
        }
        for (id, entry) in services(file) {
            // Disabled on purpose, and not because it was nobody's any more.
            let disabled = overlay.services.get(id).is_some_and(|change| {
                change.disabled
                    && change
                        .entry
                        .as_ref()
                        .is_none_or(|entry| holds_somebody(&entry.options))
            });
            let Some(written) = options(entry).filter(|_| !disabled) else {
                continue;
            };
            let missing = missing(written, service(merged, id).and_then(options), &person);
            if !missing.is_empty() {
                add(service_key(id), missing.join(", "));
            }
        }
    }
    found.sort_by(|a, b| (&a.person, &a.key).cmp(&(&b.person, &b.key)));
    found.dedup();
    found
}

/// Whether two entries open the same thing with the same credential, whoever
/// they name.
fn same_account(a: &ServiceEntry, b: &ServiceEntry) -> bool {
    let options = |entry: &ServiceEntry| {
        let mut options = entry.options.clone();
        for key in ["person", "readers"].into_iter().chain(RIGHTS) {
            options.remove(key);
        }
        options
    };
    (&a.adapter, &a.url, &a.token_file) == (&b.adapter, &b.url, &b.token_file)
        && options(a) == options(b)
}

/// Whether `person` can have in `kept` what the options `given` say, without
/// taking it from who has it there.
fn leaves_room(kept: &toml::Table, given: &toml::Table, person: &str) -> bool {
    if owned_by(kept, person) {
        return true;
    }
    !kept.contains_key("person") && (!owned_by(given, person) || !holds_somebody(kept))
}

/// Writes in `overlay` what `file` says of `named`, exactly: what the user
/// gets from then on is a setting made here, as if it had been given by hand.
/// `merged` is what runs now.
///
/// # Errors
///
/// When the file does not say it any more, or says it in a shape that cannot
/// be read, and when the service is another account since it was changed in
/// Settings, or somebody else's there.
pub fn give_named(
    file: &toml::Table,
    overlay: &mut Overlay,
    merged: &toml::Table,
    named: &NamedInFile,
) -> Result<(), String> {
    let (person, key) = (&named.person, &named.key);
    let gone = || format!("[{key}] in the file does not name \"{person}\"");
    if key.starts_with("access.") {
        let grant = rule_in(file, key)
            .and_then(|rule| rule.people.get(person).cloned())
            .ok_or_else(gone)?;
        let mut rule = rule_in(merged, key).unwrap_or_default();
        rule.people.insert(person.clone(), grant);
        overlay.access.insert(key.clone(), rule);
        return Ok(());
    }
    if let Some(id) = key.strip_prefix("sections.") {
        let mut sees: Vec<String> = readers_lists(merged)
            .into_iter()
            .filter(|(one, readers)| one != id && readers.contains(person))
            .map(|(one, _)| one)
            .collect();
        sees.push(id.to_string());
        let change = overlay.people.get_mut(person);
        change
            .ok_or_else(|| format!("{}: not made here", person_key(person)))?
            .sees = Some(sees);
        return Ok(());
    }
    let id = key.strip_prefix("services.").ok_or_else(gone)?;
    let written = service(file, id).ok_or_else(gone)?;
    let given = options(written).ok_or_else(gone)?;
    let kept = overlay.services.get(id).and_then(|one| one.entry.clone());
    let theirs = file_service(file, merged, id).ok_or_else(gone)?;
    if let Some(kept) = &kept {
        if !same_account(&theirs, kept) || !leaves_room(&kept.options, given, person) {
            return Err(format!(
                "{key} was changed in Settings, to another account or to somebody else's: the file does not speak of that one. Link \"{person}\" to it on their page"
            ));
        }
    }
    let mut entry: ServiceEntry = match (service(merged, id), kept) {
        (Some(now), _) => now.clone().try_into().map_err(|e| format!("{key}: {e}"))?,
        (None, Some(kept)) => kept,
        (None, None) => theirs,
    };
    if owned_by(given, person) {
        let name = toml::Value::String(person.clone());
        entry.options.insert("person".into(), name);
    }
    if lists(given, person) && !lists(&entry.options, person) && !owned_by(&entry.options, person) {
        let readers = entry
            .options
            .entry("readers")
            .or_insert_with(|| toml::Value::Array(Vec::new()));
        if let toml::Value::Array(readers) = readers {
            readers.push(toml::Value::String(person.clone()));
        }
    }
    for right_of in RIGHTS {
        if let Some(words) = right(given, right_of, person) {
            table_mut(&mut entry.options, right_of)?.insert(person.clone(), words.clone());
        }
    }
    let change = overlay.services.entry(id.to_string()).or_default();
    change.entry = Some(entry);
    change.disabled = false;
    Ok(())
}
