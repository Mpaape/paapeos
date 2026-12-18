//! The settings and people actions of the catalog (ADR 30), turned into
//! the settings use cases' edits.

use super::{done, json_of, off, read, Ran, Refused};
use crate::people::last_way_in;
use crate::settings::{Edit, LinkKind, SettingsError};
use crate::Service;
use paapeos_core::api::actions::{DryRun, ErrorBody, ErrorKind};
use paapeos_core::config::ResolverEntry;
use paapeos_core::model::Principal;
use paapeos_core::model::Role;
use paapeos_core::settings::{SectionLayout, ServiceRequest};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

use super::catalog::{
    PEOPLE_ADD, PEOPLE_END_SESSION, PEOPLE_INVITE, PEOPLE_LINK, PEOPLE_REMOVE, PEOPLE_SET,
    SETTINGS_DISABLE, SETTINGS_INTERFACE, SETTINGS_NETWORK, SETTINGS_REMOVE, SETTINGS_RESET,
    SETTINGS_RESTORE, SETTINGS_SERVICE,
};

/// The envelope of a refusal of the settings use cases.
pub(crate) fn settings_error(error: SettingsError) -> ErrorBody {
    let message = error.to_string();
    match error {
        SettingsError::Forbidden(_) => ErrorBody::new(ErrorKind::Forbidden, message),
        SettingsError::Off => {
            ErrorBody::new(ErrorKind::Disabled, message).needs("[settings] enabled")
        }
        SettingsError::Refused(refusal) => {
            ErrorBody::new(ErrorKind::Invalid, message).needs(refusal.field)
        }
        SettingsError::Invalid(_) => ErrorBody::new(ErrorKind::Invalid, message),
        SettingsError::Conflict { .. } => {
            ErrorBody::new(ErrorKind::Conflict, message).needs("version")
        }
        SettingsError::NotFound(_) => ErrorBody::new(ErrorKind::NotFound, message),
        SettingsError::Store(_) | SettingsError::NotAudited(_) => {
            ErrorBody::new(ErrorKind::Unavailable, message)
        }
    }
}

/// `resolvers` as a list of `{name, address}`, or lines of `name address`
/// (a line with one word is an address named after itself).
fn resolvers(value: &Value) -> Result<Vec<ResolverEntry>, ErrorBody> {
    let bad =
        |message: &str| ErrorBody::new(ErrorKind::Invalid, message.to_string()).needs("resolvers");
    match value {
        Value::String(text) => Ok(text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(|line| match line.rsplit_once(char::is_whitespace) {
                Some((name, address)) => ResolverEntry {
                    name: name.trim().to_string(),
                    address: address.to_string(),
                },
                None => ResolverEntry {
                    name: line.to_string(),
                    address: line.to_string(),
                },
            })
            .collect()),
        Value::Array(_) => {
            serde_json::from_value(value.clone()).map_err(|_| bad("a list of {name, address}"))
        }
        _ => Err(bad("a list of {name, address}, or lines of text")),
    }
}

/// `names` as a list, or one per line.
fn names(value: &Value) -> Result<Vec<String>, ErrorBody> {
    match value {
        Value::String(text) => Ok(text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_string)
            .collect()),
        Value::Array(_) => serde_json::from_value(value.clone())
            .map_err(|_| ErrorBody::new(ErrorKind::Invalid, "a list of names").needs("names")),
        _ => Err(ErrorBody::new(ErrorKind::Invalid, "a list of names").needs("names")),
    }
}

/// A person's role, as the actions of people take it.
fn role(value: &Value) -> Result<Role, ErrorBody> {
    match value.as_str() {
        Some("operator") => Ok(Role::Operator),
        Some("viewer") => Ok(Role::Viewer),
        Some("member") => Ok(Role::Member),
        _ => Err(ErrorBody::new(ErrorKind::Invalid, "operator, viewer or member").needs("role")),
    }
}

#[derive(Deserialize)]
struct Versioned {
    version: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Interface {
    #[serde(default)]
    default_lang: Option<String>,
    #[serde(default)]
    theme: Option<String>,
    #[serde(default)]
    shell: Option<bool>,
    #[serde(default)]
    sections: BTreeMap<String, SectionLayout>,
    #[allow(dead_code)]
    version: u64,
}

/// The edit an action's arguments ask for, and the version they read.
fn edit(id: &str, arguments: &Map<String, Value>) -> Result<(Edit, u64), ErrorBody> {
    let version = read::<Versioned>(&Map::from_iter(
        arguments
            .get("version")
            .map(|v| ("version".to_string(), v.clone())),
    ))?
    .version;
    let mut rest = arguments.clone();
    rest.remove("version");
    let text = |name: &str| -> Result<String, ErrorBody> {
        rest.get(name)
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| {
                ErrorBody::new(ErrorKind::Invalid, format!("{name} is required")).needs(name)
            })
    };
    let edit = match id {
        SETTINGS_SERVICE => {
            let mut fields = rest.clone();
            // Options arrive as JSON; they are read as TOML values.
            let options = fields.remove("options");
            let mut request: ServiceRequest = read(&fields)?;
            if let Some(options) = options {
                let table: toml::Table = serde_json::from_value(options).map_err(|error| {
                    ErrorBody::new(ErrorKind::Invalid, format!("options: {error}")).needs("options")
                })?;
                request.options = Some(table);
            }
            Edit::Service(request)
        }
        SETTINGS_DISABLE => Edit::Disable {
            id: text("id")?,
            disabled: rest
                .get("disabled")
                .and_then(Value::as_bool)
                .unwrap_or(true),
        },
        SETTINGS_REMOVE => Edit::Remove { id: text("id")? },
        SETTINGS_RESET => Edit::Reset { key: text("key")? },
        SETTINGS_RESTORE => Edit::Restore {
            version: rest.get("to").and_then(Value::as_u64).unwrap_or_default(),
        },
        SETTINGS_NETWORK => Edit::Network {
            resolvers: rest.get("resolvers").map(resolvers).transpose()?,
            names: rest.get("names").map(names).transpose()?,
        },
        PEOPLE_ADD | PEOPLE_SET => Edit::Person {
            name: text("name")?,
            display: rest
                .get("display")
                .and_then(Value::as_str)
                .map(str::to_string),
            role: rest.get("role").map(role).transpose()?,
            sees: rest.get("sees").map(names).transpose()?,
            new: id == PEOPLE_ADD,
        },
        PEOPLE_REMOVE => Edit::RemovePerson {
            name: text("name")?,
        },
        PEOPLE_LINK => Edit::Link {
            person: text("name")?,
            service: text("service")?,
            how: match text("as")?.as_str() {
                "owner" => LinkKind::Owner,
                "reader" => LinkKind::Reader,
                _ => return Err(ErrorBody::new(ErrorKind::Invalid, "owner or reader").needs("as")),
            },
            linked: rest.get("linked").and_then(Value::as_bool).unwrap_or(true),
        },
        SETTINGS_INTERFACE => {
            let interface: Interface = read(arguments)?;
            Edit::Interface {
                default_lang: interface.default_lang,
                theme: interface.theme,
                shell: interface.shell,
                sections: interface.sections,
            }
        }
        other => {
            return Err(ErrorBody::new(
                ErrorKind::UnknownAction,
                format!("this server offers no action \"{other}\""),
            ))
        }
    };
    Ok((edit, version))
}

impl Service {
    /// Runs a settings action, or its dry run.
    pub(super) async fn run_settings(
        &self,
        actor: &Principal,
        id: &str,
        arguments: &Map<String, Value>,
        dry_run: bool,
    ) -> Result<crate::settings::Saved, ErrorBody> {
        let Some(settings) = self.settings() else {
            return Err(off("[settings] enabled", "changing settings"));
        };
        let (edit, version) = edit(id, arguments)?;
        settings
            .save(actor, version, edit, dry_run)
            .await
            .map_err(settings_error)
    }

    /// A settings action, inside its operation.
    pub(super) async fn run_settings_call(
        &self,
        actor: &Principal,
        id: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Ran, Refused> {
        let saved = self.run_settings(actor, id, arguments, false).await?;
        Ok(done(json_of(&saved)))
    }

    /// What a settings action would change, and for a service whether it
    /// answers.
    pub(super) async fn settings_dry_run(
        &self,
        actor: &Principal,
        id: &str,
        arguments: &Map<String, Value>,
    ) -> Result<DryRun, ErrorBody> {
        let saved = self.run_settings(actor, id, arguments, true).await?;
        let keys: Vec<&str> = saved.changes.iter().map(|c| c.key.as_str()).collect();
        let reason = match &saved.probe {
            Some(probe) => format!(
                "it would change {}; the service is {}{}",
                if keys.is_empty() {
                    "nothing".to_string()
                } else {
                    keys.join(", ")
                },
                probe.health.slug(),
                probe
                    .detail
                    .as_deref()
                    .map(|d| format!(": {d}"))
                    .unwrap_or_default()
            ),
            None => format!("it would change {}", keys.join(", ")),
        };
        Ok(DryRun {
            action: id.to_string(),
            dry_run: true,
            would_run: true,
            reason,
            plan: Some(json_of(&saved)),
        })
    }

    /// Ends a session or revokes a credential, through authentication.
    pub(super) async fn run_people(
        &self,
        actor: &Principal,
        id: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Ran, Refused> {
        let Some(people) = self.people() else {
            return Err(ErrorBody::new(
                ErrorKind::NotConfigured,
                "sessions and credentials are not kept on this server",
            )
            .into());
        };
        if !actor.role.may_act() {
            return Err(
                ErrorBody::new(ErrorKind::Forbidden, format!("{id} needs an operator")).into(),
            );
        }
        let target = arguments
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let unavailable = |error: String| ErrorBody::new(ErrorKind::Unavailable, error);
        if id == PEOPLE_INVITE {
            let code = arguments
                .get("code")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let remember = arguments
                .get("remember")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let person = arguments
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default();
            return match people.invite_device(actor, person, code, remember).await {
                Ok(true) => Ok(done(json!({ "done": true, "person": person }))),
                Ok(false) => Err(ErrorBody::new(
                    ErrorKind::NotFound,
                    "no device waits with this code: it shows a new one after ten minutes",
                )
                .needs("code")
                .into()),
                Err(why) => Err(ErrorBody::new(ErrorKind::Forbidden, why).into()),
            };
        }
        let ended = if id == PEOPLE_END_SESSION {
            people
                .end_session(actor, &target)
                .await
                .map_err(unavailable)?
        } else {
            let credentials = people.credentials(actor).await.map_err(unavailable)?;
            if last_way_in(&people.ways_in(), &credentials, &target) {
                return Err(ErrorBody::new(
                    ErrorKind::State,
                    "this is the last way an operator has in: issue another, or add an operator token to the file, first",
                )
                .into());
            }
            people
                .revoke_credential(actor, &target)
                .await
                .map_err(unavailable)?
        };
        match ended {
            Some(event) => Ok(done(json!({ "done": true, "event": event }))),
            None => {
                Err(ErrorBody::new(ErrorKind::NotFound, "no such session or credential").into())
            }
        }
    }
}
