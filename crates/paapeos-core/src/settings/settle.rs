//! The saved settings that do not fit the configuration file any more.
//!
//! The file and the settings change apart, so a saved setting may stop
//! fitting: a section that is gone, a channel with another name, an adapter
//! that takes other options. [`settle`] finds which ones, so that the server
//! runs with all the others, and says what stands in place of each. What it
//! may leave out, and how, follows one rule: **what decides who reaches
//! something is never dropped, it closes**.
//!
//! | Saved setting | In its place |
//! |---|---|
//! | `access.*` | a rule that grants nobody anything |
//! | `services.<id>` | the file's service, for nobody; no service when the file has none. Its saved entry may have taken somebody out, or have been disabled |
//! | `people.<name>`: a section that does not name its readers | the other sections of that user |
//! | `people.<name>`: no role, now that the file gives none | the user is removed |
//! | `people.<name>`: an account or a display name | the user without them; they sign in in another way |
//! | the interface, the network, the routes | the file's value |
//!
//! That somebody was removed, their role and their generation are never left
//! out: with those in the way, the server does not start.

use super::{
    access_key, access_place, merge, no_such_section, no_such_service, person_key, service_key,
    Overlay, PersonChange,
};
use crate::access::Rule;
use crate::roster::{readers_lists, role_of};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// A saved setting that is not in force, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct LeftOut {
    /// The setting's key, such as `services.films`.
    pub key: String,
    /// Why it does not fit the file.
    pub why: String,
}

impl std::fmt::Display for LeftOut {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.why.starts_with(&self.key) {
            f.write_str(&self.why)
        } else {
            write!(f, "{}: {}", self.key, self.why)
        }
    }
}

/// The settings in force, and those left out of them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Settled {
    /// What is laid over the file.
    pub overlay: Overlay,
    /// What was saved and is not in it as it was saved.
    pub left_out: Vec<LeftOut>,
}

fn has_service(file: &toml::Table, id: &str) -> bool {
    file.get("services")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .any(|entry| entry.get("id").and_then(toml::Value::as_str) == Some(id))
}

/// Whether the file has the service `id` in the older form, `[providers.<id>]`:
/// no change made in Settings can be laid over that one.
fn is_provided(file: &toml::Table, id: &str) -> bool {
    let providers = file.get("providers");
    providers.is_some_and(|providers| providers.get(id).is_some())
}

/// Whether the file gives `name` a role: by a token or in `[people]`.
fn gives_role(file: &toml::Table, name: &str) -> bool {
    let is_role = |value: Option<&toml::Value>| {
        value
            .and_then(toml::Value::as_str)
            .is_some_and(|role| role_of(role).is_some())
    };
    let token = file
        .get("auth")
        .and_then(|auth| auth.get("tokens")?.as_array())
        .into_iter()
        .flatten()
        .any(|token| {
            token.get("name").and_then(toml::Value::as_str) == Some(name)
                && is_role(token.get("role"))
        });
    token
        || is_role(
            file.get("people")
                .and_then(|people| people.get(name)?.get("role")),
        )
}

/// `saved` without what [`merge`] could not lay over `file`, or what would
/// leave a user without a role.
#[must_use]
pub fn fitting(file: &toml::Table, saved: &Overlay) -> Settled {
    let mut overlay = saved.clone();
    let mut left_out = Vec::new();
    let mut leave = |key: String, why: String| left_out.push(LeftOut { key, why });
    let mut closed = Vec::new();
    overlay.services.retain(|id, change| {
        let there = change.entry.is_some() || has_service(file, id);
        if !there {
            leave(service_key(id), no_such_service(id));
            if is_provided(file, id) {
                closed.push(access_key("services", id));
            }
        }
        there
    });
    overlay.access.retain(|key, _| {
        let valid = access_place(key).is_some();
        if !valid {
            leave(key.clone(), "not the key of an access rule".to_string());
        }
        valid
    });
    for key in closed {
        overlay.access.insert(key, Rule::default());
    }
    let sections: BTreeSet<String> = readers_lists(file).into_iter().map(|(id, _)| id).collect();
    for (name, change) in &mut overlay.people {
        if change.removed {
            continue;
        }
        if change.role.is_none() && !gives_role(file, name) {
            leave(
                person_key(name),
                "the file gives this user no role any more, and none was given here".to_string(),
            );
            *change = PersonChange {
                removed: true,
                ..PersonChange::default()
            };
            continue;
        }
        if let Some(sees) = &mut change.sees {
            sees.retain(|id| {
                let there = sections.contains(id);
                if !there {
                    leave(person_key(name), no_such_section(name, id));
                }
                there
            });
        }
    }
    Settled { overlay, left_out }
}

/// `saved` with what stands in place of every key that is not in `kept`.
fn keeping(file: &toml::Table, saved: &Overlay, kept: &BTreeSet<String>) -> Overlay {
    let mut now = saved.clone();
    let mut closed = Vec::new();
    for key in saved.keys() {
        if kept.contains(&key) {
            continue;
        }
        if let Some(id) = key.strip_prefix("services.") {
            now.services.remove(id);
            if has_service(file, id) || is_provided(file, id) {
                closed.push(access_key("services", id));
            }
        } else if key.starts_with("access.") {
            closed.push(key);
        } else if let Some(name) = key.strip_prefix("people.") {
            if let Some(change) = now.people.get_mut(name) {
                change.display = None;
                if let Some(accounts) = &mut change.accounts {
                    accounts.clear();
                }
            }
        } else {
            now = now.without(&key);
        }
    }
    // Last: whatever rule was saved about a service that is left out, nobody
    // reaches it.
    for key in closed {
        now.access.insert(key, Rule::default());
    }
    now
}

/// The settings to run with: `saved` when all of it, over `file`, passes
/// `check`; otherwise as much of it as does, with what is left out closed.
///
/// `check` reads and builds a merged configuration as the start does. It is
/// asked once when everything fits, and about as many times as the number of
/// settings has binary digits for each one that does not.
///
/// # Errors
///
/// What is wrong, when `file` does not pass with even the least of the
/// settings: who was removed, their roles, and everything else closed.
pub fn settle(
    file: &toml::Table,
    saved: &Overlay,
    check: &dyn Fn(&toml::Table) -> Result<(), String>,
) -> Result<Settled, String> {
    let Settled {
        overlay: fitted,
        mut left_out,
    } = fitting(file, saved);
    let fits = |overlay: &Overlay| merge(file, overlay).and_then(|merged| check(&merged));
    if fits(&fitted).is_ok() {
        return Ok(Settled {
            overlay: fitted,
            left_out,
        });
    }
    let mut kept = BTreeSet::new();
    fits(&keeping(file, &fitted, &kept))?;
    let with = |kept: &BTreeSet<String>, more: &[String]| {
        let all = kept.iter().chain(more).cloned().collect();
        fits(&keeping(file, &fitted, &all))
    };
    let mut rest = fitted.keys();
    let mut aside = Vec::new();
    while !rest.is_empty() && with(&kept, &rest).is_err() {
        // The first key with which it stops passing.
        let (mut good, mut bad) = (0, rest.len());
        while bad - good > 1 {
            let middle = good + (bad - good) / 2;
            if with(&kept, &rest[..middle]).is_ok() {
                good = middle;
            } else {
                bad = middle;
            }
        }
        let after = rest.split_off(bad);
        aside.extend(rest.pop());
        kept.extend(rest);
        rest = after;
    }
    kept.extend(rest);
    // One may only have waited for another that came after it.
    for key in aside {
        match with(&kept, std::slice::from_ref(&key)) {
            Ok(()) => {
                kept.insert(key);
            }
            Err(why) => left_out.push(LeftOut { key, why }),
        }
    }
    left_out.sort_by(|a, b| a.key.cmp(&b.key));
    Ok(Settled {
        overlay: keeping(file, &fitted, &kept),
        left_out,
    })
}
