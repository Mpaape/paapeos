//! The people of the house, as the configuration and Settings give them
//! (ADR 44).
//!
//! A person is a name, a role and an optional display name. The roster is
//! read from a configuration table (the file alone, or the file with the
//! settings changed from paapeOS over it): every holder of an
//! `[[auth.tokens]]` entry is a person, the file may declare people with no
//! token as `[people.<name>]`, and `[people.<name>] removed = true` takes a
//! person out, their token with them. The sections a person reads are
//! those whose `readers.people` name them.
//!
//! These types do no I/O and name no transport.
//!
//! # Examples
//!
//! ```
//! use paapeos_core::model::Role;
//! use paapeos_core::roster::Roster;
//!
//! let table: toml::Table = toml::from_str(
//!     "[[auth.tokens]]\nname = \"ops\"\nrole = \"operator\"\nsha256 = \"00\"\n\
//!      [people.ana]\nrole = \"member\"\ndisplay = \"Ana\"\n",
//! )
//! .unwrap();
//! let roster = Roster::from_table(&table).unwrap();
//! assert_eq!(roster.role("ana"), Some(Role::Member));
//! assert_eq!(roster.role("ops"), Some(Role::Operator));
//! assert!(roster.has_operator());
//! ```

use crate::model::Role;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// What the origin of a session let in for a person starts with: the
/// session lives while that person is in the roster with the same role.
pub const PERSON_ORIGIN: &str = "person:";

/// The origin of a session let in for the person `name`, of the
/// `generation` of their access in the roster ([`Person::access_generation`]): a person
/// added again under the same name is another generation, and inherits
/// none of the devices of the one before.
///
/// ```
/// use paapeos_core::roster::{person_origin, person_of_origin};
///
/// assert_eq!(person_origin("ana", 0), "person:ana");
/// assert_eq!(person_origin("ana", 7), "person:ana#7");
/// assert_eq!(person_of_origin("person:ana#7"), Some(("ana", 7)));
/// assert_eq!(person_of_origin("person:ana"), Some(("ana", 0)));
/// assert_eq!(person_of_origin("token:00"), None);
/// ```
#[must_use]
pub fn person_origin(name: &str, generation: u64) -> String {
    if generation == 0 {
        format!("{PERSON_ORIGIN}{name}")
    } else {
        format!("{PERSON_ORIGIN}{name}#{generation}")
    }
}

/// The person and the generation an origin of [`person_origin`] names.
#[must_use]
pub fn person_of_origin(origin: &str) -> Option<(&str, u64)> {
    let rest = origin.strip_prefix(PERSON_ORIGIN)?;
    match rest.split_once('#') {
        None => Some((rest, 0)),
        Some((name, generation)) => Some((name, generation.parse().ok()?)),
    }
}

/// The storage owner of a roster identity: the bare name for generation `0`,
/// so existing state keeps working, and `name#generation` for a later identity.
/// A person added again under a freed name therefore inherits none of the
/// former person's name-keyed state.
///
/// ```
/// use paapeos_core::roster::state_key;
///
/// assert_eq!(state_key("ana", 0), "ana");
/// assert_eq!(state_key("ana", 7), "ana#7");
/// ```
#[must_use]
pub fn state_key(name: &str, generation: u64) -> String {
    if generation == 0 {
        name.to_string()
    } else {
        format!("{name}#{generation}")
    }
}

/// The longest display name, in characters.
pub const DISPLAY_MAX: usize = 64;

/// Whether `text` may be a display name: 1 to 64 characters, none of them
/// a control character.
///
/// ```
/// use paapeos_core::roster::valid_display;
///
/// assert!(valid_display("Ana Souza"));
/// assert!(!valid_display(""));
/// assert!(!valid_display("a\nb"));
/// assert!(!valid_display("a\u{202e}b"));
/// ```
#[must_use]
pub fn valid_display(text: &str) -> bool {
    let count = text.trim().chars().count();
    (1..=DISPLAY_MAX).contains(&count) && !text.chars().any(|c| c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200b}'..='\u{200f}' | '\u{feff}'))
}

/// The name, as everything records it, of a person who typed `shown`: its
/// letters without accents and its digits in lower case, `-` for what stands
/// between words. `None` when nothing of it is left, or it may be no name
/// ([`crate::credentials::valid_name`]).
///
/// ```
/// use paapeos_core::roster::name_for;
///
/// assert_eq!(name_for("Ana Lúcia").as_deref(), Some("ana-lucia"));
/// assert_eq!(name_for(" Bo ").as_deref(), Some("bo"));
/// assert_eq!(name_for("\u{1F600}"), None);
/// assert_eq!(name_for("SSO 1"), None);
/// ```
#[must_use]
pub fn name_for(shown: &str) -> Option<String> {
    let plain: String = icu_normalizer::DecomposingNormalizerBorrowed::new_nfkd()
        .normalize(shown)
        .chars()
        .filter(|letter| !('\u{300}'..='\u{36f}').contains(letter))
        .map(|letter| match letter {
            letter if letter.is_ascii_alphanumeric() => letter.to_ascii_lowercase(),
            letter if letter.is_alphanumeric() => '\u{0}',
            _ => ' ',
        })
        .filter(|letter| *letter != '\u{0}')
        .collect();
    let name = plain.split_whitespace().collect::<Vec<_>>().join("-");
    crate::credentials::valid_name(&name).then_some(name)
}

/// `[people.<name>]`: a person the file or Settings declares.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PersonEntry {
    /// Their role; when absent, the role of their token.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<Role>,
    /// The name people read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<String>,
    /// Taken out of the roster, their token with them.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub removed: bool,
    /// Which person of this name it is: Settings gives a person it adds a
    /// generation of their own, so that someone added later under a freed
    /// name inherits nothing of the one before. Absent, `0`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generation: Option<u64>,
    /// Version of the most recent access change; defaults to the identity generation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access_generation: Option<u64>,
}

/// One person of the roster.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Person {
    /// The name they are known by everywhere: the audit log, sessions,
    /// `options.person`, `readers`. It never changes.
    pub name: String,
    /// The name people read, when one was given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<String>,
    /// What they may do.
    pub role: Role,
    /// Whether a token of the file is theirs.
    pub token: bool,
    /// The sections whose readers name them, by id.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sees: Vec<String>,
    /// Which person of this name it is ([`PersonEntry::generation`]).
    #[serde(default)]
    pub generation: u64,
    /// Changes whenever the role changes, invalidating issued authentication.
    #[serde(default)]
    pub access_generation: u64,
}

impl Person {
    /// The display name, or the name.
    #[must_use]
    pub fn shown(&self) -> &str {
        self.display.as_deref().unwrap_or(&self.name)
    }
}

/// The people of the house.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Roster {
    people: BTreeMap<String, Person>,
    removed: BTreeSet<String>,
    provider_operators: bool,
}

fn role_of(text: &str) -> Option<Role> {
    match text {
        "operator" => Some(Role::Operator),
        "viewer" => Some(Role::Viewer),
        "member" => Some(Role::Member),
        _ => None,
    }
}

impl Roster {
    /// The roster a configuration table gives.
    ///
    /// # Errors
    ///
    /// A sentence naming the key: a name that is not valid
    /// ([`crate::credentials::valid_name`]), a role that is not one of a
    /// person, a display name that is empty, too long or holds control
    /// characters, a key `[people.<name>]` does not take, or a person
    /// declared with no role and no token.
    pub fn from_table(table: &toml::Table) -> Result<Roster, String> {
        let mut roster = Roster::default();
        let auth = table.get("auth").and_then(toml::Value::as_table);
        let tokens = auth
            .and_then(|auth| auth.get("tokens"))
            .and_then(toml::Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let mut token_roles = BTreeMap::new();
        for token in tokens {
            let (Some(name), Some(role)) = (
                token.get("name").and_then(toml::Value::as_str),
                token.get("role").and_then(toml::Value::as_str),
            ) else {
                // `[auth]` itself says what is wrong with such an entry.
                continue;
            };
            if let Some(role) = role_of(role) {
                token_roles.insert(name.to_string(), role);
            }
        }
        let declared: BTreeMap<String, PersonEntry> = match table.get("people") {
            None => BTreeMap::new(),
            Some(value) => value
                .clone()
                .try_into()
                .map_err(|error: toml::de::Error| format!("[people]: {error}"))?,
        };
        for (name, entry) in &declared {
            if !crate::credentials::valid_name(name) {
                return Err(format!(
                    "people.{name}: not a valid name (1 to 64 letters, digits, - _ .)"
                ));
            }
            if let Some(role) = entry.role {
                if !role.for_people() {
                    return Err(format!(
                        "people.{name}.role must be operator, viewer or member"
                    ));
                }
            }
            if let Some(display) = &entry.display {
                if !valid_display(display) {
                    return Err(format!(
                        "people.{name}.display must be 1 to {DISPLAY_MAX} characters, none of them a control character"
                    ));
                }
            }
            if entry.removed {
                roster.removed.insert(name.clone());
            }
        }
        let names: BTreeSet<&String> = token_roles.keys().chain(declared.keys()).collect();
        for name in names {
            if roster.removed.contains(name) {
                continue;
            }
            let entry = declared.get(name);
            let token = token_roles.get(name).copied();
            let Some(role) = entry.and_then(|entry| entry.role).or(token) else {
                return Err(format!(
                    "people.{name}: give a role (operator, viewer or member); no token gives one"
                ));
            };
            roster.people.insert(
                name.clone(),
                Person {
                    name: name.clone(),
                    display: entry.and_then(|entry| entry.display.clone()),
                    role,
                    token: token.is_some()
                        && entry.and_then(|entry| entry.generation).unwrap_or(0) == 0,
                    sees: Vec::new(),
                    generation: entry.and_then(|entry| entry.generation).unwrap_or(0),
                    access_generation: entry
                        .and_then(|entry| entry.access_generation.or(entry.generation))
                        .unwrap_or(0),
                },
            );
        }
        for (id, readers) in readers_lists(table) {
            for name in readers {
                if let Some(person) = roster.people.get_mut(&name) {
                    person.sees.push(id.clone());
                }
            }
        }
        roster.provider_operators = auth
            .and_then(|auth| auth.get("mode"))
            .and_then(toml::Value::as_str)
            == Some("oidc")
            && auth
                .and_then(|auth| auth.get("oidc"))
                .and_then(|oidc| oidc.get("operator_groups"))
                .and_then(toml::Value::as_array)
                .is_some_and(|groups| {
                    groups
                        .iter()
                        .any(|group| group.as_str().is_some_and(|g| !g.trim().is_empty()))
                });
        Ok(roster)
    }

    /// The roster of tokens alone: each holder a person with the token's
    /// role. What authentication starts from before the configuration's
    /// roster is handed to it.
    #[must_use]
    pub fn of_tokens(tokens: impl IntoIterator<Item = (String, Role)>) -> Roster {
        Roster {
            people: tokens
                .into_iter()
                .map(|(name, role)| {
                    let person = Person {
                        name: name.clone(),
                        display: None,
                        role,
                        token: true,
                        sees: Vec::new(),
                        generation: 0,
                        access_generation: 0,
                    };
                    (name, person)
                })
                .collect(),
            ..Roster::default()
        }
    }

    /// The person `name`, when they are in the roster.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&Person> {
        self.people.get(name)
    }

    /// The person a typed name means: by the name people read, or by their
    /// own, whatever the case of its letters.
    #[must_use]
    pub fn called(&self, typed: &str) -> Option<&Person> {
        let typed = typed.trim().to_lowercase();
        let is = |text: &str| text.trim().to_lowercase() == typed;
        let mut people = self.people.values();
        people
            .clone()
            .find(|person| is(&person.name))
            .or_else(|| people.find(|person| is(person.shown())))
    }

    /// The role of the person `name`, when they are in the roster.
    #[must_use]
    pub fn role(&self, name: &str) -> Option<Role> {
        self.get(name).map(|person| person.role)
    }

    /// The generation of the person `name`, when they are in the roster.
    #[must_use]
    pub fn generation(&self, name: &str) -> Option<u64> {
        self.get(name).map(|person| person.generation)
    }

    /// The generation of the current sign-in authority, including role changes.
    #[must_use]
    pub fn access_generation(&self, name: &str) -> Option<u64> {
        self.get(name).map(|person| person.access_generation)
    }

    /// Whether `name` was taken out of the roster here: a token with that
    /// name is refused.
    #[must_use]
    pub fn removed(&self, name: &str) -> bool {
        self.removed.contains(name)
    }

    /// Every person, by name.
    pub fn people(&self) -> impl Iterator<Item = &Person> {
        self.people.values()
    }

    /// How many people.
    #[must_use]
    pub fn len(&self) -> usize {
        self.people.len()
    }

    /// Whether nobody is in it.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.people.is_empty()
    }

    /// Whether some group of the identity provider makes an operator.
    #[must_use]
    pub fn provider_operators(&self) -> bool {
        self.provider_operators
    }

    /// Whether an operator other than `but` remains: a person of the
    /// roster, or a group of the provider.
    #[must_use]
    pub fn operator_besides(&self, but: Option<&str>) -> bool {
        self.provider_operators
            || self
                .people
                .values()
                .any(|person| person.role == Role::Operator && Some(person.name.as_str()) != but)
    }

    /// Whether the house has an operator at all.
    #[must_use]
    pub fn has_operator(&self) -> bool {
        self.operator_besides(None)
    }
}

/// The sections of `table` that name their readers, with the people they
/// name, by section id.
#[must_use]
pub fn readers_lists(table: &toml::Table) -> Vec<(String, Vec<String>)> {
    table
        .get("sections")
        .and_then(toml::Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter_map(|section| {
            let id = section.get("id")?.as_str()?.to_string();
            let readers = section.get("readers")?.as_table()?;
            let people = readers
                .get("people")
                .and_then(toml::Value::as_array)
                .map(|list| {
                    list.iter()
                        .filter_map(|name| name.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            Some((id, people))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(raw: &str) -> toml::Table {
        toml::from_str(raw).unwrap()
    }

    const TOKENS: &str = "[[auth.tokens]]\nname = \"ops\"\nrole = \"operator\"\nsha256 = \"00\"\n\
                          [[auth.tokens]]\nname = \"tv\"\nrole = \"viewer\"\nsha256 = \"11\"\n";

    #[test]
    fn the_tokens_of_the_file_are_the_first_people() {
        let roster = Roster::from_table(&table(TOKENS)).unwrap();
        assert_eq!(roster.len(), 2);
        let ops = roster.get("ops").unwrap();
        assert!(ops.token);
        assert_eq!(ops.role, Role::Operator);
        assert_eq!(ops.shown(), "ops");
        assert!(roster.has_operator());
        assert!(!roster.operator_besides(Some("ops")));
    }

    #[test]
    fn people_declared_here_win_over_their_token_and_may_have_none() {
        let raw = format!(
            "{TOKENS}[people.tv]\nrole = \"member\"\ndisplay = \"Living room\"\n\
             [people.ana]\nrole = \"member\"\n"
        );
        let roster = Roster::from_table(&table(&raw)).unwrap();
        assert_eq!(roster.role("tv"), Some(Role::Member));
        assert_eq!(roster.get("tv").unwrap().shown(), "Living room");
        assert!(!roster.get("ana").unwrap().token);
    }

    #[test]
    fn a_typed_name_means_who_is_shown_with_it() {
        let raw = format!("{TOKENS}[people.ana]\nrole = \"member\"\ndisplay = \"Ana Lúcia\"\n");
        let roster = Roster::from_table(&table(&raw)).unwrap();
        for typed in ["ANA LÚCIA", " ana ", "Ana"] {
            assert_eq!(roster.called(typed).unwrap().name, "ana", "{typed}");
        }
        assert_eq!(roster.called("OPS").unwrap().name, "ops");
        assert!(roster.called("Ana L").is_none());
        assert!(roster.called("").is_none());
    }

    #[test]
    fn a_removed_person_leaves_with_their_token() {
        let raw = format!("{TOKENS}[people.tv]\nremoved = true\n");
        let roster = Roster::from_table(&table(&raw)).unwrap();
        assert!(roster.get("tv").is_none());
        assert!(roster.removed("tv"));
        assert!(!roster.removed("ops"));
    }

    #[test]
    fn what_is_not_a_person_is_refused() {
        for (raw, key) in [
            ("[people.\"a b\"]\nrole = \"member\"\n", "people.a b"),
            ("[people.ana]\nrole = \"machine\"\n", "people.ana.role"),
            (
                "[people.ana]\nrole = \"member\"\ndisplay = \"\"\n",
                "people.ana.display",
            ),
            ("[people.ana]\ndisplay = \"Ana\"\n", "people.ana"),
            (
                "[people.ana]\nrole = \"member\"\ntoken = \"x\"\n",
                "[people]",
            ),
            ("[people.sso-1]\nrole = \"member\"\n", "people.sso-1"),
        ] {
            let error = Roster::from_table(&table(raw)).unwrap_err();
            assert!(error.starts_with(key), "{raw}: {error}");
        }
    }

    #[test]
    fn a_person_sees_the_sections_whose_readers_name_them() {
        let raw = format!(
            "{TOKENS}[people.ana]\nrole = \"member\"\n\
             [[sections]]\nid = \"money\"\n[sections.readers]\npeople = [\"ana\", \"ops\"]\n\
             [[sections]]\nid = \"open\"\n"
        );
        let roster = Roster::from_table(&table(&raw)).unwrap();
        assert_eq!(roster.get("ana").unwrap().sees, vec!["money".to_string()]);
        assert_eq!(roster.get("tv").unwrap().sees, Vec::<String>::new());
        assert_eq!(
            readers_lists(&table(&raw)),
            vec![("money".into(), vec!["ana".into(), "ops".into()])]
        );
    }

    #[test]
    fn a_group_of_the_provider_counts_as_an_operator() {
        let raw = "[auth]\nmode = \"oidc\"\n[auth.oidc]\noperator_groups = [\"lab-admins\"]\n\
                   [people.ana]\nrole = \"member\"\n";
        let roster = Roster::from_table(&table(raw)).unwrap();
        assert!(roster.provider_operators());
        assert!(roster.has_operator());
        let off = Roster::from_table(&table("[people.ana]\nrole = \"member\"\n")).unwrap();
        assert!(!off.has_operator());
    }
}
