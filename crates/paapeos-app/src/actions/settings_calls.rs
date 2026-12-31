//! The settings and people actions of the catalog (ADR 30), turned into
//! the settings use cases' edits.

use super::{done, json_of, off, read, Ran, Refused};
use crate::people::last_way_in;
use crate::sessions::FirstDay;
use crate::settings::{Edit, GrantChange, LinkKind, Settings, SettingsError};
use crate::Service;
use paapeos_core::access::{link_slug, Level};
use paapeos_core::api::actions::{DryRun, ErrorBody, ErrorKind};
use paapeos_core::comms::Route;
use paapeos_core::config::ResolverEntry;
use paapeos_core::model::{Audience, Principal, Role};
use paapeos_core::people::Asker;
use paapeos_core::service::Capability;
use paapeos_core::settings::{access_key, rule_in, SectionLayout, ServiceRequest};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

use super::catalog::{
    ACCESS_SET, PEOPLE_ADD, PEOPLE_END_SESSION, PEOPLE_FROM_FILE, PEOPLE_LINK, PEOPLE_REMOVE,
    PEOPLE_SET, PEOPLE_UNLINK_ACCOUNT, SETTINGS_DISABLE, SETTINGS_INTERFACE, SETTINGS_NETWORK,
    SETTINGS_REMOVE, SETTINGS_RESET, SETTINGS_RESTORE, SETTINGS_ROUTE, SETTINGS_ROUTE_REMOVE,
    SETTINGS_ROUTE_SWITCH, SETTINGS_SERVICE,
};

/// What a refusal needs when who asks must prove who they are first.
pub const PROOF: &str = "proof";

/// The envelope of a refusal of the settings use cases.
pub(crate) fn settings_error(error: SettingsError) -> ErrorBody {
    let message = error.to_string();
    match error {
        SettingsError::Forbidden(_) => ErrorBody::new(ErrorKind::Forbidden, message),
        SettingsError::Unproven => ErrorBody::new(ErrorKind::Forbidden, message).needs(PROOF),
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

/// The route `settings_comms_route_set` describes. A kind that does not
/// exist is refused by the check of the whole configuration.
fn route(arguments: &Map<String, Value>) -> Result<Route, ErrorBody> {
    let mut fields = arguments.clone();
    fields.remove("index");
    for name in ["kinds", "channels"] {
        if let Some(value) = fields.get(name) {
            let list = names(value).map_err(|error| error.needs(name))?;
            fields.insert(name.to_string(), json!(list));
        }
    }
    read(&fields)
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

/// `only` as the capabilities it names; the word `all` is every one.
fn capabilities(value: &Value) -> Result<Vec<Capability>, ErrorBody> {
    let words = names(value).map_err(|error| error.needs("only"))?;
    if words == ["all"] {
        return Ok(Vec::new());
    }
    let bad = |message: String| ErrorBody::new(ErrorKind::Invalid, message).needs("only");
    if words.is_empty() {
        return Err(bad("name a capability, or \"all\"".into()));
    }
    words
        .into_iter()
        .map(|word| {
            Capability::ALL
                .into_iter()
                .chain(Capability::PERSONAL)
                .find(|capability| capability.slug() == word)
                .ok_or_else(|| bad(format!("\"{word}\" is not a capability of a service")))
        })
        .collect()
}

/// The change `access_set` describes.
fn access(arguments: &Map<String, Value>) -> Result<Edit, ErrorBody> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Access {
        kind: String,
        id: String,
        #[serde(default)]
        person: Option<String>,
        #[serde(default)]
        household: bool,
        #[serde(default)]
        may: Option<Level>,
        #[serde(default)]
        only: Option<Value>,
        #[serde(default)]
        agents: Option<bool>,
    }
    let asked: Access = read(arguments)?;
    let invalid =
        |message: &str, field: &str| ErrorBody::new(ErrorKind::Invalid, message).needs(field);
    let key = match asked.kind.as_str() {
        "service" => access_key("services", &asked.id),
        "app" => access_key("apps", &asked.id),
        "link" => access_key("links", &link_slug(&asked.id)),
        _ => return Err(invalid("service, app or link", "kind")),
    };
    let grant = match (asked.person, asked.household, asked.may) {
        (Some(_), true, _) => {
            return Err(invalid("give person or household, not both", "person"));
        }
        (None, false, None) if asked.agents.is_some() && asked.only.is_none() => None,
        (None, false, _) => return Err(invalid("give person or household", "person")),
        (_, _, None) => {
            return Err(invalid("none, discover, open, read or operate", "may"));
        }
        (person, _, Some(may)) => Some(GrantChange {
            person,
            may,
            only: asked.only.as_ref().map(capabilities).transpose()?,
        }),
    };
    Ok(Edit::Access {
        key,
        grant,
        agents: asked.agents,
        audience: Audience::Viewer,
    })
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
            measure: rest.get("measure").and_then(Value::as_bool),
        },
        SETTINGS_ROUTE | SETTINGS_ROUTE_REMOVE => {
            let index = rest
                .get("index")
                .and_then(Value::as_u64)
                .map(|index| usize::try_from(index).unwrap_or(usize::MAX));
            let route = (id == SETTINGS_ROUTE).then(|| route(&rest)).transpose()?;
            Edit::Routes { index, route }
        }
        SETTINGS_ROUTE_SWITCH => Edit::RouteSwitch {
            kind: text("kind")?
                .parse()
                .map_err(|error: String| ErrorBody::new(ErrorKind::Invalid, error).needs("kind"))?,
            // A form sends them as one text, a program as a list.
            channels: match rest.get("channels") {
                Some(Value::String(text)) => text
                    .split([',', '\n'])
                    .map(str::trim)
                    .filter(|one| !one.is_empty())
                    .map(str::to_string)
                    .collect(),
                Some(list) => names(list).map_err(|error| error.needs("channels"))?,
                None => Vec::new(),
            },
        },
        PEOPLE_ADD | PEOPLE_SET => Edit::Person {
            name: text("name")?,
            display: rest
                .get("display")
                .and_then(Value::as_str)
                .map(str::to_string),
            role: rest.get("role").map(role).transpose()?,
            sees: rest.get("sees").map(names).transpose()?,
            accounts: rest
                .get("accounts")
                .map(|list| names(list).map_err(|error| error.needs("accounts")))
                .transpose()?,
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
        PEOPLE_FROM_FILE => Edit::FromFile {
            person: text("name")?,
            key: rest.get("key").and_then(Value::as_str).map(str::to_string),
        },
        ACCESS_SET => access(&rest)?,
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
    ///
    /// Whoever does not administer the server changes only what is there for
    /// them (ADR 49): what is hidden answers as an id nothing has. Of what
    /// changed they are told what they may read.
    pub(super) async fn run_settings(
        &self,
        asker: &Asker,
        actor: &Principal,
        id: &str,
        arguments: &Map<String, Value>,
        dry_run: bool,
    ) -> Result<crate::settings::Saved, ErrorBody> {
        let Some(settings) = self.settings() else {
            return Err(off("[settings] enabled", "changing settings"));
        };
        let (mut edit, version) = edit(id, arguments)?;
        let service = self.administered_by(asker);
        if let Edit::Access { key, audience, .. } = &mut edit {
            settings.may_change(actor).map_err(settings_error)?;
            *audience = service.audience_of(settings, key).await?;
        }
        let mut saved = settings
            .save_seeing(actor, version, edit, dry_run, service)
            .await
            .map_err(settings_error)?;
        saved.changes = service.told_changes(asker, saved.changes);
        Ok(saved)
    }

    /// Who uses, by role, the service, app or link the access rule `key` is
    /// about; refused when there is no such thing and no rule about it, or
    /// none for this caller.
    async fn audience_of(&self, settings: &Settings, key: &str) -> Result<Audience, ErrorBody> {
        let merged = settings.merged();
        let things = self
            .things(&merged, settings.file(), &settings.current())
            .await
            .map_err(super::app_error)?;
        let there = self.finds_setting(key);
        match things.into_iter().find(|thing| thing.key() == key) {
            Some(thing) if there => Ok(thing.audience),
            None if there && rule_in(&merged, key).is_some() => Ok(Audience::Viewer),
            _ => Err(ErrorBody::new(
                ErrorKind::NotFound,
                format!("there is nothing \"{key}\" could be about"),
            )
            .needs("id")),
        }
    }

    /// A settings action, inside its operation.
    pub(super) async fn run_settings_call(
        &self,
        asker: &Asker,
        actor: &Principal,
        id: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Ran, Refused> {
        let saved = self
            .run_settings(asker, actor, id, arguments, false)
            .await?;
        Ok(done(json_of(&saved)))
    }

    /// What a settings action would change, and for a service whether it
    /// answers.
    pub(super) async fn settings_dry_run(
        &self,
        asker: &Asker,
        actor: &Principal,
        id: &str,
        arguments: &Map<String, Value>,
    ) -> Result<DryRun, ErrorBody> {
        let saved = self.run_settings(asker, actor, id, arguments, true).await?;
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

    /// Ends a session, revokes a credential or unlinks an account, through
    /// authentication.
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
        let text = |name: &str| {
            arguments
                .get(name)
                .and_then(Value::as_str)
                .unwrap_or_default()
        };
        let target = text("id").to_string();
        let unavailable = |error: String| ErrorBody::new(ErrorKind::Unavailable, error);
        let ended = if id == PEOPLE_END_SESSION {
            people
                .end_session(actor, &target)
                .await
                .map_err(unavailable)?
        } else if id == PEOPLE_UNLINK_ACCOUNT {
            // It decides who signs in as whom, as the accounts themselves do.
            FirstDay::over()
                .map_err(|day| settings_error(SettingsError::Forbidden(day.to_string())))?;
            if let Some(settings) = self.settings() {
                settings.trusts(actor).map_err(settings_error)?;
            }
            let unlinked = people
                .unlink_account(actor, text("name"), text("account"))
                .await
                .map_err(unavailable)?;
            if unlinked.is_none() {
                return Err(ErrorBody::new(
                    ErrorKind::NotFound,
                    "nobody signed in with that account of that person",
                )
                .into());
            }
            unlinked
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
