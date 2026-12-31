//! Settings changed from paapeOS itself (ADR 30): the use cases.
//!
//! The overlay ([`paapeos_core::settings::Overlay`]) is kept in the state
//! store, under `settings/current` and, for each earlier version,
//! `settings/history/<version>`. A save is one path, whoever asks:
//!
//! 1. the caller is checked: an operator, a person or a client a person
//!    approved; an agent's or an app's credential only when `[settings]
//!    agents` names it;
//! 2. the new overlay is built from the request, and what it may not hold
//!    is refused ([`paapeos_core::settings::ServiceRequest::entry`],
//!    [`paapeos_core::settings::check_files`]);
//! 3. the file and the new overlay are merged and the whole result is built
//!    by the composition root ([`Apply::prepare`]), exactly as at start; a
//!    dry run stops here;
//! 4. the version the caller read is compared with the current one;
//! 5. the request is audited, the version written, the result swapped in,
//!    and each changed key audited with its old and new value.
//!
//! Saves are serialised, so the comparison and the write cannot
//! interleave; one process opens the store.

use crate::Service;
use paapeos_core::access::{AccessPolicy, Grant, Level, Resource, Rule, Subject};
use paapeos_core::async_trait;
use paapeos_core::comms::Route;
use paapeos_core::config::{ResolverEntry, ServiceEntry};
use paapeos_core::credentials::{holder, ActorKind};
use paapeos_core::model::{time, Audience, AuditEvent, AuditOutcome, Health, Principal, Role};
use paapeos_core::ports::{AuditLog, StateStore};
use paapeos_core::presentation::i18n::Lang;
use paapeos_core::roster::{account_address, Person, Roster, ACCOUNTS_MAX};
use paapeos_core::service::Capability;
use paapeos_core::settings::{
    self, access_key, changes, check_files, merge, rule_in, service_key, Change, LeftOut,
    NamedInFile, Overlay, Policy, Refusal, SectionLayout, ServiceChange, ServiceRequest, Settled,
    Version, HISTORY_KEPT,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

/// Where the current version is kept.
pub const CURRENT_KEY: &str = "settings/current";
/// The prefix of earlier versions.
pub const HISTORY_PREFIX: &str = "settings/history/";
/// What the audit log calls a change of settings.
pub const CHANGE_ACTION: &str = "settings.change";

/// A result built and ready to be swapped in.
#[async_trait]
pub trait Prepared: Send {
    /// What the screen should say about it: what needs a restart.
    fn notes(&self) -> Vec<String>;
    /// Puts it in place of the running one, and ends at once what no
    /// longer has a place in it (the devices of a person removed, ADR 44).
    async fn swap(self: Box<Self>);
}

/// What the composition root does with a merged configuration: build all
/// of it, as at start, without serving it yet; and try one service.
#[async_trait]
pub trait Apply: Send + Sync {
    /// Whether a person has a live operator device that survives the proposed roster.
    async fn operator_devices(&self, _roster: &Roster) -> Vec<String> {
        Vec::new()
    }

    /// Whether `person` signs in by themselves with what the settings do not
    /// say: a password kept here (ADR 89).
    fn signs_in_alone(&self, _person: &Person) -> bool {
        false
    }

    /// Reads and checks `merged` as `paaped --check` reads the file, and
    /// builds every adapter, channel and workflow.
    ///
    /// # Errors
    ///
    /// What is wrong, naming the key.
    async fn prepare(&self, merged: &toml::Table) -> Result<Box<dyn Prepared>, String>;

    /// Whether `merged` can be served: [`prepare`](Self::prepare) without
    /// keeping what it builds. Asked only while a saved setting does not fit
    /// the file, to tell it from the others.
    ///
    /// # Errors
    ///
    /// What is wrong, naming the key.
    fn check(&self, _merged: &toml::Table) -> Result<(), String> {
        Ok(())
    }

    /// Whether the service `id` of `merged` answers.
    ///
    /// # Errors
    ///
    /// When `merged` cannot be built or has no such service.
    async fn probe(&self, merged: &toml::Table, id: &str) -> Result<Probe, String>;
}

/// Whether a service answered when it was tried.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Probe {
    /// Up, down or unknown.
    pub health: Health,
    /// What it said, when it did not answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Why a change was not made.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum SettingsError {
    /// The caller may not change settings.
    Forbidden(String),
    /// The change lets an account sign in that could not before, or gives
    /// more to a user who signs in by themselves, and all that says who asks
    /// is a cookie, which may be a copy (ADR 84).
    Unproven,
    /// `[settings] enabled = false`.
    Off,
    /// A field of the request is refused.
    Refused(Refusal),
    /// The result does not pass the checks of the file, or changes nothing.
    Invalid(String),
    /// Another save came first: the version read is not the current one.
    Conflict {
        /// The current version.
        current: u64,
    },
    /// No such version or key.
    NotFound(String),
    /// The store failed.
    Store(String),
    /// The audit log could not record the request, so nothing was done.
    NotAudited(String),
}

impl std::fmt::Display for SettingsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SettingsError::Forbidden(why) => f.write_str(why),
            SettingsError::Unproven => f.write_str(
                "nothing was changed: giving an account, or a higher role to a user who signs in alone, is done only within five minutes of proving who you are (/login?why=prove), or with a token",
            ),
            SettingsError::Off => {
                f.write_str("settings are read only here: [settings] enabled = false")
            }
            SettingsError::Refused(refusal) => refusal.fmt(f),
            SettingsError::Invalid(why) | SettingsError::NotFound(why) => f.write_str(why),
            SettingsError::Conflict { current } => write!(
                f,
                "the settings changed since they were read: version {current} is current; read them again"
            ),
            SettingsError::Store(why) => write!(f, "the settings could not be kept: {why}"),
            SettingsError::NotAudited(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for SettingsError {}

impl From<Refusal> for SettingsError {
    fn from(refusal: Refusal) -> SettingsError {
        SettingsError::Refused(refusal)
    }
}

/// One change asked for.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Edit {
    /// Add a service, or change one (field by field).
    Service(ServiceRequest),
    /// Leave a service out, or take it back.
    Disable {
        /// The service.
        id: String,
        /// Out (`true`) or back (`false`).
        disabled: bool,
    },
    /// Remove a service added here.
    Remove {
        /// The service.
        id: String,
    },
    /// Back to the file's value.
    Reset {
        /// The key ([`settings::known_key`]).
        key: String,
    },
    /// The DNS servers and names compared.
    Network {
        /// The DNS servers, whole, when given.
        resolvers: Option<Vec<ResolverEntry>>,
        /// The names, whole, when given.
        names: Option<Vec<String>>,
        /// Whether the network measures itself, when given.
        measure: Option<bool>,
    },
    /// The communications routes (`comms.routes`), saved as a whole list.
    Routes {
        /// The route, counted from 1; `None` adds one at the end.
        index: Option<usize>,
        /// What it becomes; `None` removes it.
        route: Option<Route>,
    },
    /// The channels one kind of message goes to: the routes
    /// (`comms.routes`) are rewritten so that nothing else changes.
    RouteSwitch {
        /// The kind of message.
        kind: paapeos_core::comms::MessageKind,
        /// The channels it goes to, by their names in `[comms.channels]`;
        /// every other one is turned off for it.
        channels: Vec<String>,
    },
    /// The interface everyone starts from.
    Interface {
        /// The default language.
        default_lang: Option<String>,
        /// The default theme.
        theme: Option<String>,
        /// The shell on or off.
        shell: Option<bool>,
        /// Sections' order and visibility, field by field.
        sections: BTreeMap<String, SectionLayout>,
    },
    /// The overlay as it was at an earlier version.
    Restore {
        /// That version.
        version: u64,
    },
    /// Add a person, or change one (ADR 44): absent fields keep theirs.
    Person {
        /// Their name: what everything records them as. It never changes.
        name: String,
        /// The name people read; empty forgets the one given here.
        display: Option<String>,
        /// Their role.
        role: Option<Role>,
        /// Exactly the sections, among those that name their readers, they
        /// read.
        sees: Option<Vec<String>>,
        /// Exactly their accounts at the identity provider (ADR 84).
        accounts: Option<Vec<String>>,
        /// A new person: refused when the name is taken.
        new: bool,
    },
    /// Take a person out, with their sections and accounts.
    RemovePerson {
        /// Their name.
        name: String,
    },
    /// Link a person to an account of a service, or unlink them.
    Link {
        /// The person.
        person: String,
        /// The service: an inbox, a photo library, a folder.
        service: String,
        /// How: theirs alone (`options.person`) or shared with them
        /// (`options.readers`).
        how: LinkKind,
        /// Linked (`true`) or not (`false`).
        linked: bool,
    },
    /// Give a user made here what the file gives their name
    /// ([`settings::named_in_file`]).
    FromFile {
        /// The user.
        person: String,
        /// Only what the file says at this key; everything when `None`.
        key: Option<String>,
    },
    /// Who may use one service, installed app or link (ADR 49).
    Access {
        /// The rule ([`settings::access_key`]).
        key: String,
        /// Who gets what; `None` leaves the grants as they are.
        grant: Option<GrantChange>,
        /// Whether agents and apps get what their owner is granted, when
        /// given.
        agents: Option<bool>,
        /// Who uses it by role while it has no rule.
        audience: Audience,
    },
}

/// What one person, or the household, is granted from now on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrantChange {
    /// The person; `None` for the household.
    pub person: Option<String>,
    /// How far they get; [`Level::None`] takes the grant away.
    pub may: Level,
    /// The only capabilities of a service it covers, every one when empty;
    /// `None` keeps those they have.
    pub only: Option<Vec<Capability>>,
}

/// The rule that says what the roles say now of something `audience` sees:
/// what the first change of a resource without a rule starts from, so that
/// it changes nobody else's access. Programs are left out of it.
fn rule_of_roles(roster: &Roster, audience: Audience) -> Rule {
    let roles = AccessPolicy::default();
    let people = roster
        .people()
        .filter_map(|person| {
            let principal = Principal {
                name: person.name.clone(),
                role: person.role,
            };
            let grant = roles.grant(&Subject::person(&principal), &Resource::App("", audience))?;
            Some((principal.name, grant))
        })
        .collect();
    Rule {
        people,
        ..Rule::default()
    }
}

/// How a person is linked to an account (ADR 31, 43).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkKind {
    /// The account is theirs alone: `options.person`.
    Owner,
    /// The account is shared with them: `options.readers`.
    Reader,
}

impl LinkKind {
    /// The option of the service it sets.
    #[must_use]
    pub fn option(self) -> &'static str {
        match self {
            LinkKind::Owner => "person",
            LinkKind::Reader => "readers",
        }
    }
}

/// The routes of `merged`; refused while `[comms]` is off in the file.
fn routes_of(merged: &toml::Table) -> Result<Vec<Route>, SettingsError> {
    let comms = merged.get("comms").and_then(toml::Value::as_table);
    let on = comms
        .and_then(|comms| comms.get("enabled"))
        .and_then(toml::Value::as_bool);
    if on != Some(true) {
        return Err(SettingsError::Invalid(
            "there is nothing to route: [comms] enabled = false in the file".into(),
        ));
    }
    match comms.and_then(|comms| comms.get("routes")) {
        Some(list) => list
            .clone()
            .try_into()
            .map_err(|error| SettingsError::Invalid(format!("comms.routes: {error}"))),
        None => Ok(Vec::new()),
    }
}

/// The routes of `merged` with one added, replaced or removed.
fn edited_routes(
    merged: &toml::Table,
    index: Option<usize>,
    route: Option<Route>,
) -> Result<Vec<Route>, SettingsError> {
    let mut routes = routes_of(merged)?;
    let at = match index {
        Some(number) if number == 0 || number > routes.len() => {
            return Err(SettingsError::NotFound(format!("no route number {number}")))
        }
        Some(number) => Some(number - 1),
        None => None,
    };
    match (at, route) {
        (Some(at), Some(route)) => routes[at] = route,
        (Some(at), None) => {
            routes.remove(at);
        }
        (None, Some(route)) => routes.push(route),
        (None, None) => return Err(SettingsError::Invalid("give the route's index".into())),
    }
    Ok(routes)
}

/// What a save, or its dry run, answers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    /// The version now current (the one read, for a dry run).
    pub version: u64,
    /// What changes (or would change).
    pub changes: Vec<Change>,
    /// What still needs a restart, in plain words.
    pub notes: Vec<String>,
    /// For a service, whether it answered when tried.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probe: Option<Probe>,
    /// Whether nothing was written.
    pub dry_run: bool,
}

struct Live {
    version: Version,
    /// Why the overlay is not what runs, when it is not.
    ignored: Option<String>,
    /// What runs of the overlay.
    in_force: Overlay,
    /// What of it does not fit the file, and so does not run as saved.
    left_out: Vec<LeftOut>,
}

/// The settings use cases.
pub struct Settings {
    store: Arc<dyn StateStore>,
    audit: Arc<dyn AuditLog>,
    file: toml::Table,
    policy: Policy,
    apply: Arc<dyn Apply>,
    saving: tokio::sync::Mutex<()>,
    live: RwLock<Live>,
}

fn store_error(error: impl std::fmt::Display) -> SettingsError {
    SettingsError::Store(error.to_string())
}

fn history_key(version: u64) -> String {
    format!("{HISTORY_PREFIX}{version:020}")
}

/// The current version kept in `store`; version 0, empty, when there is
/// none.
///
/// # Errors
///
/// When the store cannot be read, or holds something that is not a
/// version (written by hand or by a newer release).
pub async fn load(store: &dyn StateStore) -> Result<Version, String> {
    match store.get(CURRENT_KEY).await.map_err(|e| e.to_string())? {
        None => Ok(Version::empty()),
        Some(bytes) => serde_json::from_slice(&bytes)
            .map_err(|error| format!("the saved settings cannot be read: {error}")),
    }
}

/// Saves an empty overlay as a new version, keeping the history: what
/// `paaped settings reset` does with the server stopped. Answers the new
/// version, or `None` when the overlay was already empty.
///
/// # Errors
///
/// When the store cannot be read or written.
pub async fn reset(store: &dyn StateStore, by: &str) -> Result<Option<u64>, String> {
    let (version, empty) = match load(store).await {
        Ok(current) => (current.version, current.overlay.is_empty()),
        // Unreadable: start again from nothing, after the highest version
        // the history knows.
        Err(_) => {
            let keys = store
                .keys(HISTORY_PREFIX)
                .await
                .map_err(|e| e.to_string())?;
            let last = keys
                .iter()
                .filter_map(|k| k.strip_prefix(HISTORY_PREFIX)?.parse::<u64>().ok())
                .max()
                .unwrap_or(0);
            (last, false)
        }
    };
    if empty {
        return Ok(None);
    }
    let next = Version {
        version: version + 1,
        at: time::now_unix(),
        by: by.to_string(),
        keys: vec!["*".to_string()],
        overlay: Overlay::default(),
    };
    write(store, &next).await?;
    Ok(Some(next.version))
}

async fn write(store: &dyn StateStore, version: &Version) -> Result<(), String> {
    let bytes = serde_json::to_vec(version).map_err(|e| e.to_string())?;
    store
        .put(&history_key(version.version), bytes.clone())
        .await
        .map_err(|e| e.to_string())?;
    store
        .put(CURRENT_KEY, bytes)
        .await
        .map_err(|e| e.to_string())?;
    // The oldest versions beyond what is kept.
    if version.version > HISTORY_KEPT as u64 {
        let keys = store
            .keys(HISTORY_PREFIX)
            .await
            .map_err(|e| e.to_string())?;
        let floor = version.version - HISTORY_KEPT as u64;
        for key in keys {
            let old = key
                .strip_prefix(HISTORY_PREFIX)
                .and_then(|v| v.parse::<u64>().ok());
            if old.is_some_and(|old| old <= floor) {
                store.delete(&key).await.map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(())
}

/// The `[[services]]` entry `id` of `table`, read as an entry.
#[must_use]
pub fn service_in(table: &toml::Table, id: &str) -> Option<ServiceEntry> {
    table
        .get("services")?
        .as_array()?
        .iter()
        .find(|entry| entry.get("id").and_then(toml::Value::as_str) == Some(id))
        .and_then(|entry| entry.clone().try_into().ok())
}

/// Refuses a change of the roster that would leave the house with no
/// operator, or one by which `actor`, an operator, takes themselves out or
/// gives up their role while no other operator remains (ADR 44).
///
/// # Errors
///
/// [`SettingsError::Refused`] naming the person, or
/// [`SettingsError::Invalid`] when `after` holds no readable roster.
pub fn keeps_an_operator(
    actor: &Principal,
    before: &toml::Table,
    after: &toml::Table,
    devices: &[String],
) -> Result<(), SettingsError> {
    let after = Roster::from_table(after).map_err(SettingsError::Invalid)?;
    let was_operator = Roster::from_table(before)
        .ok()
        .and_then(|roster| roster.role(&actor.name))
        == Some(Role::Operator);
    let still_operator = after.role(&actor.name) == Some(Role::Operator);
    let can_enter = |except: Option<&str>| {
        after.provider_operators()
            || after.people().any(|person| {
                person.role == Role::Operator
                    && Some(person.name.as_str()) != except
                    && (person.token || devices.contains(&person.name))
            })
    };
    if was_operator && !still_operator && !can_enter(Some(&actor.name)) {
        return Err(SettingsError::Refused(Refusal {
            field: "name".into(),
            message: "you are the only operator: make another person an operator first".into(),
        }));
    }
    if !can_enter(None) {
        return Err(SettingsError::Refused(Refusal {
            field: "role".into(),
            message: "this would leave no operator: keep at least one person who is an operator"
                .into(),
        }));
    }
    Ok(())
}

fn person_refusal(field: &str, message: impl Into<String>) -> SettingsError {
    SettingsError::Refused(Refusal {
        field: field.into(),
        message: message.into(),
    })
}

/// The addresses `listed` for a person, as the roster keeps them.
fn account_addresses(listed: &[String]) -> Result<Vec<String>, SettingsError> {
    let mut addresses: Vec<String> = Vec::new();
    for text in listed {
        let address = account_address(text.trim()).ok_or_else(|| {
            person_refusal(
                "accounts",
                "one e-mail address per line, each with one @ and no space",
            )
        })?;
        if !addresses.contains(&address) {
            addresses.push(address);
        }
    }
    if addresses.len() > ACCOUNTS_MAX {
        return Err(person_refusal(
            "accounts",
            format!("at most {ACCOUNTS_MAX} addresses"),
        ));
    }
    Ok(addresses)
}

/// Whether the request running now is of a program that is not a person's
/// client: it changes settings only when `[settings] agents` names it, and
/// does not administer what is hidden from it.
fn asked_by_a_program() -> bool {
    matches!(
        crate::audit::current().and_then(|context| context.kind),
        Some(ActorKind::Agent | ActorKind::App | ActorKind::Machine | ActorKind::Unknown)
    )
}

/// The person a service `actor` adds is private to (ADR 49): the one named,
/// or whoever adds it. `None` when it is `ruled`: it has a rule already. A
/// program must say whose it is.
fn first_user(
    actor: &Principal,
    named: Option<&str>,
    merged: &toml::Table,
    ruled: bool,
) -> Result<Option<String>, SettingsError> {
    if let Some(name) = named {
        let roster = Roster::from_table(merged).map_err(SettingsError::Invalid)?;
        if roster.get(name).is_none() {
            return Err(person_refusal(
                "private_to",
                format!("no person \"{name}\""),
            ));
        }
        return Ok(Some(name.to_string()));
    }
    if ruled {
        return Ok(None);
    }
    match crate::audit::current().and_then(|context| context.kind) {
        None | Some(ActorKind::Person | ActorKind::Client) => {
            Ok(Some(holder(&actor.name).to_string()))
        }
        Some(_) => Err(person_refusal(
            "private_to",
            "a program names the person a new service is for: nobody else sees it until they are granted it",
        )),
    }
}

/// Whether `edit` changes who may do what: a person made anything but a new
/// member without an account at the provider, changed or taken out, or an
/// earlier version put back. A device let in today does none of it (ADR 86):
/// it could make the administrator it may not admit, take out the one who
/// would remove it, or give a way in that outlives it.
fn gives_or_takes_authority(edit: &Edit) -> bool {
    match edit {
        Edit::Person {
            role,
            new,
            accounts,
            ..
        } => {
            let accounts = accounts.as_ref().is_some_and(|some| !some.is_empty());
            !new || role.is_some_and(Role::may_read) || accounts
        }
        Edit::RemovePerson { .. } | Edit::Restore { .. } => true,
        Edit::Reset { key } => key.starts_with("people."),
        _ => false,
    }
}

/// How many names [`Settings::admit_person`] tries.
const ADMITTED_NAMES: usize = 20;

/// Resolves a path as the system does; `None` when it does not exist.
fn resolve(path: &Path) -> Option<PathBuf> {
    std::fs::canonicalize(path).ok()
}

impl Settings {
    /// The use cases over `store`, for the file read as `file`, with the
    /// version `loaded` and, when the server could not run it, why.
    #[must_use]
    pub fn new(
        store: Arc<dyn StateStore>,
        audit: Arc<dyn AuditLog>,
        file: toml::Table,
        policy: Policy,
        apply: Arc<dyn Apply>,
        loaded: Version,
        ignored: Option<String>,
    ) -> Settings {
        Settings {
            store,
            audit,
            file,
            policy,
            apply,
            saving: tokio::sync::Mutex::new(()),
            live: RwLock::new(Live {
                in_force: loaded.overlay.clone(),
                version: loaded,
                ignored,
                left_out: Vec::new(),
            }),
        }
    }

    /// These use cases on a server that runs only with what `settled` says
    /// of the version loaded: the rest does not fit the file.
    #[must_use]
    pub fn with_settled(self, settled: Settled) -> Settings {
        if let Ok(mut live) = self.live.write() {
            live.in_force = settled.overlay;
            live.left_out = settled.left_out;
        }
        self
    }

    /// The saved settings that do not fit the file, and why. What they were
    /// about is closed until they are changed.
    #[must_use]
    pub fn left_out(&self) -> Vec<LeftOut> {
        let live = self.live.read();
        live.map(|live| live.left_out.clone()).unwrap_or_default()
    }

    /// What the file gives by name to users made here, which they do not
    /// have.
    #[must_use]
    pub fn named_in_file(&self) -> Vec<NamedInFile> {
        settings::named_in_file(&self.file, &self.current().overlay, &self.merged())
    }

    /// The version current now.
    #[must_use]
    pub fn current(&self) -> Version {
        self.live
            .read()
            .map(|live| live.version.clone())
            .unwrap_or_else(|_| Version::empty())
    }

    /// Why the server applies only the roster changes from the overlay.
    #[must_use]
    pub fn ignored(&self) -> Option<String> {
        self.live.read().ok().and_then(|live| live.ignored.clone())
    }

    /// The file's table, as read at start.
    #[must_use]
    pub fn file(&self) -> &toml::Table {
        &self.file
    }

    /// `[settings]`.
    #[must_use]
    pub fn policy(&self) -> &Policy {
        &self.policy
    }

    /// What runs: the file with the overlay over it, or only its roster and
    /// access changes when the rest of the overlay is ignored.
    #[must_use]
    pub fn merged(&self) -> toml::Table {
        let in_force = self
            .live
            .read()
            .map(|live| live.in_force.clone())
            .unwrap_or_default();
        if self.ignored().is_some() || !self.policy.enabled {
            return merge(&self.file, &in_force.people_only())
                .unwrap_or_else(|_| self.file.clone());
        }
        merge(&self.file, &in_force).unwrap_or_else(|_| self.file.clone())
    }

    /// The file with `overlay` over it, but for what cannot be laid there:
    /// what a change reads of the settings as they would be. The whole of it
    /// is checked before it is saved ([`Self::settled`]).
    fn laid(&self, overlay: &Overlay) -> Result<toml::Table, SettingsError> {
        let fitting = settings::fitting(&self.file, overlay).overlay;
        merge(&self.file, &fitting).map_err(SettingsError::Invalid)
    }

    /// What would run of `overlay`. Everything in it must fit the file, but
    /// for what did not already, which stays as it is: a setting to repair
    /// never keeps another from being changed.
    fn settled(&self, overlay: &Overlay) -> Result<Settled, String> {
        let known = self.left_out();
        if known.is_empty() {
            return Ok(Settled {
                overlay: overlay.clone(),
                left_out: known,
            });
        }
        let settled = settings::settle(&self.file, overlay, &|merged| self.apply.check(merged))?;
        match settled.left_out.iter().find(|one| !known.contains(one)) {
            Some(new) => Err(new.to_string()),
            None => Ok(settled),
        }
    }

    /// The entry that a change of the service `id` starts from: the one that
    /// runs, else the one saved here, else the file's without who is not the
    /// file's any more. Of one that does not fit the file, the one saved: the
    /// file's may name whom it took out.
    fn starts_from(
        &self,
        overlay: &Overlay,
        merged: &toml::Table,
        id: &str,
    ) -> Option<ServiceEntry> {
        let key = service_key(id);
        let running = || service_in(merged, id);
        let saved = || overlay.services.get(id)?.entry.clone();
        let entry = if self.left_out().iter().any(|one| one.key == key) {
            saved()
        } else {
            running().or_else(saved)
        };
        entry.or_else(|| settings::file_service(&self.file, merged, id))
    }

    /// Refuses a change of who reaches the service of `key`, or of its rule,
    /// while that service is left out: it would be made from the file's
    /// entry, or from a rule that is not theirs, and open it.
    fn stands(&self, key: &str) -> Result<(), SettingsError> {
        let service = key.strip_prefix("access.").unwrap_or(key);
        match self.left_out().iter().find(|one| one.key == service) {
            Some(one) => Err(SettingsError::Invalid(format!(
                "{service} is closed to everybody because it does not fit the file: {}. Change it, or go back to the file's value, first",
                one.why
            ))),
            None => Ok(()),
        }
    }

    /// The earlier versions, newest first, the current one included.
    ///
    /// # Errors
    ///
    /// [`SettingsError::Store`].
    pub async fn history(&self) -> Result<Vec<Version>, SettingsError> {
        let mut keys = self.store.keys(HISTORY_PREFIX).await.map_err(store_error)?;
        keys.reverse();
        let mut versions = Vec::new();
        for key in keys {
            if let Some(bytes) = self.store.get(&key).await.map_err(store_error)? {
                if let Ok(version) = serde_json::from_slice::<Version>(&bytes) {
                    versions.push(version);
                }
            }
        }
        Ok(versions)
    }

    /// Whether `actor` may change settings: an operator who is a person,
    /// a client a person approved, or a program `[settings] agents` names.
    ///
    /// # Errors
    ///
    /// [`SettingsError::Forbidden`] or [`SettingsError::Off`].
    pub fn may_change(&self, actor: &Principal) -> Result<(), SettingsError> {
        if !actor.role.may_act() {
            return Err(SettingsError::Forbidden(
                "only an operator changes settings".to_string(),
            ));
        }
        self.trusts(actor)?;
        if !self.policy.enabled {
            return Err(SettingsError::Off);
        }
        Ok(())
    }

    /// Whether `actor` is a person, a client of theirs, or a program
    /// `[settings] agents` names: who may change anything about people.
    pub(crate) fn trusts(&self, actor: &Principal) -> Result<(), SettingsError> {
        if asked_by_a_program() && !self.policy.agents.contains(&actor.name) {
            return Err(SettingsError::Forbidden(
                "an agent's or an app's credential reads settings but changes them only when [settings] agents names it".to_string(),
            ));
        }
        Ok(())
    }

    /// [`save_seeing`](Self::save_seeing) everything.
    #[cfg(test)]
    pub(crate) async fn save(
        &self,
        actor: &Principal,
        expected: u64,
        edit: Edit,
        dry_run: bool,
    ) -> Result<Saved, SettingsError> {
        let whole = Service::new(Default::default(), Vec::new(), std::time::Duration::ZERO);
        self.save_seeing(actor, expected, edit, dry_run, &whole)
            .await
    }

    /// Adds the person a device was approved for (ADR 86), shown as `shown`
    /// and with `role`, for `by`, and returns the name they are recorded with
    /// ([`paapeos_core::roster::name_for`]), numbered when it is taken. `first`
    /// is the first administrator of the server, whom its own command let in:
    /// until then there is no operator to keep.
    ///
    /// # Errors
    ///
    /// As a person added from Settings.
    pub async fn admit_person(
        &self,
        by: &Principal,
        shown: &str,
        role: Role,
        first: bool,
    ) -> Result<String, SettingsError> {
        if role.may_read() && !first {
            crate::sessions::FirstDay::over()
                .map_err(|day| SettingsError::Forbidden(day.to_string()))?;
        }
        let base = paapeos_core::roster::name_for(shown).unwrap_or_else(|| "user".to_string());
        let whole = Service::new(Default::default(), Vec::new(), std::time::Duration::ZERO);
        let mut refused = SettingsError::Invalid("no name is free for this person".to_string());
        // The audit log calls the server and who is not signed in by these.
        let theirs = [crate::device_login::SERVER, crate::device_login::ANONYMOUS];
        let from = if theirs.contains(&base.as_str()) {
            2
        } else {
            1
        };
        for number in from..=ADMITTED_NAMES {
            let name = match number {
                1 => base.clone(),
                _ => format!("{base}-{number}"),
            };
            let edit = Edit::Person {
                name: name.clone(),
                display: Some(shown.to_string()),
                role: Some(role),
                sees: None,
                accounts: None,
                new: true,
            };
            let expected = self.current().version;
            match self.save_as(by, expected, edit, false, &whole, first).await {
                Ok(_) => return Ok(name),
                // Taken by a person, a program or an account of the provider;
                // or somebody saved something meanwhile.
                Err(
                    error @ (SettingsError::Refused(Refusal { .. })
                    | SettingsError::Conflict { .. }),
                ) => refused = error,
                Err(error) => return Err(error),
            }
        }
        Err(refused)
    }

    /// Removes the person `name`, whom an approval created, because `by`
    /// undid it (ADR 86). The caller says that nothing else is theirs.
    ///
    /// # Errors
    ///
    /// As a person removed from Settings.
    pub async fn remove_admitted(&self, by: &Principal, name: &str) -> Result<(), SettingsError> {
        let whole = Service::new(Default::default(), Vec::new(), std::time::Duration::ZERO);
        for _ in 0..ADMITTED_NAMES {
            let edit = Edit::RemovePerson {
                name: name.to_string(),
            };
            let expected = self.current().version;
            match self.save_as(by, expected, edit, false, &whole, false).await {
                Err(SettingsError::Conflict { .. }) => {}
                done => return done.map(|_| ()),
            }
        }
        Err(SettingsError::Invalid(
            "the settings are being changed: try again".to_string(),
        ))
    }

    /// Makes the change `edit` for `actor`, on top of `expected`, the
    /// version the caller read. A dry run checks and builds everything,
    /// tries the service when the change is one, and writes nothing.
    ///
    /// `seen` is the service as they see it, the whole one for who
    /// administers the server (ADR 49): what is hidden from them is not
    /// changed, and answers as what is not there.
    ///
    /// # Errors
    ///
    /// A [`SettingsError`]; nothing is written or applied then.
    pub(crate) async fn save_seeing(
        &self,
        actor: &Principal,
        expected: u64,
        edit: Edit,
        dry_run: bool,
        seen: &Service,
    ) -> Result<Saved, SettingsError> {
        self.may_change(actor)?;
        if gives_or_takes_authority(&edit) {
            crate::sessions::FirstDay::over()
                .map_err(|day| SettingsError::Forbidden(day.to_string()))?;
        }
        // Apart: whoever saves is deep in a request already.
        Box::pin(self.save_as(actor, expected, edit, dry_run, seen, false)).await
    }

    async fn save_as(
        &self,
        actor: &Principal,
        expected: u64,
        edit: Edit,
        dry_run: bool,
        seen: &Service,
        first: bool,
    ) -> Result<Saved, SettingsError> {
        self.may_change(actor)?;
        let _saving = self.saving.lock().await;
        let current = self.current();
        if !dry_run && expected != current.version {
            return Err(SettingsError::Conflict {
                current: current.version,
            });
        }
        let before = self.merged();
        let probe_id = match &edit {
            Edit::Service(request) => Some(request.id.clone()),
            _ => None,
        };
        let overlay = self
            .edited(
                actor,
                &current.overlay,
                &before,
                edit,
                current.version + 1,
                seen,
            )
            .await?;
        // It may be about a service they were not told of.
        let refused = |why| SettingsError::Invalid(seen.cut_reason(Some(why)).unwrap_or_default());
        let settled = self.settled(&overlay).map_err(refused)?;
        let after = merge(&self.file, &settled.overlay).map_err(SettingsError::Invalid)?;
        let mut changed = changes(&before, &after);
        // What did not fit the file and is not there any more, or fits now.
        for one in self.left_out() {
            let mended = !settled.left_out.contains(&one);
            if mended && !changed.iter().any(|change| change.key == one.key) {
                changed.push(Change {
                    key: one.key,
                    old: None,
                    new: None,
                });
            }
        }
        if changed.is_empty() && !dry_run {
            return Err(SettingsError::Invalid("this changes nothing".to_string()));
        }
        if !first
            && changed
                .iter()
                .any(|change| change.key.starts_with("people."))
        {
            let roster = Roster::from_table(&after).map_err(SettingsError::Invalid)?;
            // However it comes, a version of before included: a copied cookie
            // must not become a way in that outlives it.
            if crate::audit::current().is_some_and(|context| context.cookie_alone)
                && roster.lets_in_more_than(
                    &Roster::from_table(&before).map_err(SettingsError::Invalid)?,
                    |person| self.apply.signs_in_alone(person),
                )
            {
                return Err(SettingsError::Unproven);
            }
            let devices = self.apply.operator_devices(&roster).await;
            if let Err(error) = keeps_an_operator(actor, &before, &after, &devices) {
                let _ = self
                    .audit
                    .record(AuditEvent {
                        id: String::new(),
                        at: time::rfc3339(time::now_unix()),
                        actor: actor.name.clone(),
                        action: CHANGE_ACTION.into(),
                        target: changed
                            .iter()
                            .map(|change| change.key.as_str())
                            .collect::<Vec<_>>()
                            .join(", "),
                        outcome: AuditOutcome::Refused(error.to_string()),
                        operation: None,
                        via: None,
                        reason: None,
                    })
                    .await;
                return Err(error);
            }
        }
        let prepared = self.apply.prepare(&after).await.map_err(refused)?;
        let notes = prepared.notes();
        if dry_run {
            let probe = match probe_id {
                Some(id) => {
                    Some(
                        self.apply
                            .probe(&after, &id)
                            .await
                            .unwrap_or_else(|error| Probe {
                                health: Health::Unknown,
                                detail: Some(error),
                            }),
                    )
                }
                None => None,
            };
            return Ok(Saved {
                version: current.version,
                changes: changed,
                notes,
                probe,
                dry_run: true,
            });
        }
        let keys: Vec<String> = changed.iter().map(|change| change.key.clone()).collect();
        let now = time::now_unix();
        let event = |target: String, outcome: AuditOutcome| AuditEvent {
            id: String::new(),
            at: time::rfc3339(now),
            actor: actor.name.clone(),
            action: CHANGE_ACTION.to_string(),
            target,
            outcome,
            operation: None,
            via: None,
            reason: None,
        };
        self.audit
            .record(event(keys.join(", "), AuditOutcome::Requested))
            .await
            .map_err(|error| {
                SettingsError::NotAudited(format!(
                    "the change could not be recorded, so nothing was changed: {error}"
                ))
            })?;
        let next = Version {
            version: current.version + 1,
            at: now,
            by: actor.name.clone(),
            keys,
            overlay,
        };
        if let Err(error) = write(self.store.as_ref(), &next).await {
            let _ = self
                .audit
                .record(event(
                    next.keys.join(", "),
                    AuditOutcome::Failed(error.clone()),
                ))
                .await;
            return Err(SettingsError::Store(error));
        }
        prepared.swap().await;
        if let Ok(mut live) = self.live.write() {
            live.version = next.clone();
            live.ignored = None;
            live.in_force = settled.overlay;
            live.left_out = settled.left_out;
        }
        let mut unrecorded = None;
        for change in &changed {
            let target = format!(
                "{}: {} -> {}",
                change.key,
                change.old.as_deref().unwrap_or("(not set)"),
                change.new.as_deref().unwrap_or("(not set)")
            );
            if let Err(error) = self
                .audit
                .record(event(target, AuditOutcome::Succeeded))
                .await
            {
                unrecorded = Some(error);
            }
        }
        if let Some(error) = unrecorded {
            return Err(SettingsError::NotAudited(format!(
                "version {} is saved and applied, but not every change could be recorded: {error}",
                next.version
            )));
        }
        Ok(Saved {
            version: next.version,
            changes: changed,
            notes,
            probe: None,
            dry_run: false,
        })
    }

    /// The overlay `edit` makes of `overlay`; `merged` is what runs now.
    async fn edited(
        &self,
        actor: &Principal,
        overlay: &Overlay,
        merged: &toml::Table,
        edit: Edit,
        version: u64,
        seen: &Service,
    ) -> Result<Overlay, SettingsError> {
        let mut next = overlay.clone();
        let there = |id: &str| seen.finds_setting(&service_key(id));
        let check_id = |id: &str| {
            if settings::known_key(&service_key(id)) {
                Ok(())
            } else {
                Err(SettingsError::Refused(Refusal {
                    field: "id".into(),
                    message: "a service id is lowercase letters, digits and -, at most 64".into(),
                }))
            }
        };
        match edit {
            Edit::Service(request) => {
                check_id(&request.id)?;
                let there = there(&request.id);
                let from_file = service_in(&self.file, &request.id).filter(|_| there);
                let current = self
                    .starts_from(overlay, merged, &request.id)
                    .filter(|_| there);
                let entry = request.entry(current.as_ref())?;
                check_files(&entry, from_file.as_ref(), &self.policy, &resolve)?;
                if current.is_none() {
                    let key = access_key("services", &request.id);
                    let ruled = there && rule_in(merged, &key).is_some();
                    let person = first_user(actor, request.private_to.as_deref(), merged, ruled)?;
                    // Only now, when a new one would have been added: until
                    // here it is refused in the same words.
                    if !there {
                        return Err(SettingsError::NotFound(format!(
                            "no service \"{}\"",
                            request.id
                        )));
                    }
                    if let Some(person) = person {
                        next.access.insert(key, Rule::private(&person));
                    }
                } else if request.private_to.is_some() {
                    return Err(person_refusal(
                        "private_to",
                        "only for a new service: access_set changes who may use this one",
                    ));
                }
                let change = next.services.entry(request.id.clone()).or_default();
                change.entry = Some(entry);
            }
            Edit::Disable { id, disabled } => {
                check_id(&id)?;
                let known = there(&id)
                    && (service_in(&self.file, &id).is_some()
                        || overlay.services.get(&id).is_some_and(|c| c.entry.is_some()));
                if !known {
                    return Err(SettingsError::NotFound(format!("no service \"{id}\"")));
                }
                if disabled && settings::opens_an_application(&self.file, &id) {
                    return Err(SettingsError::Invalid(format!(
                        "services.{id}: the file opens an application by it, in [forward_auth] or [openid_provider], so it cannot be disabled"
                    )));
                }
                let change = next.services.entry(id.clone()).or_default();
                change.disabled = disabled;
                if *change == ServiceChange::default() {
                    next.services.remove(&id);
                }
            }
            Edit::Remove { id } => {
                check_id(&id)?;
                if there(&id) && service_in(&self.file, &id).is_some() {
                    return Err(SettingsError::Refused(Refusal {
                        field: "id".into(),
                        message: "it is declared in the file: disable it instead, or take it out of the file".into(),
                    }));
                }
                if !there(&id) || next.services.remove(&id).is_none() {
                    return Err(SettingsError::NotFound(format!(
                        "no service \"{id}\" was added here"
                    )));
                }
                next.access.remove(&access_key("services", &id));
            }
            Edit::Reset { key } => {
                if !settings::known_key(&key) {
                    return Err(SettingsError::NotFound(format!(
                        "\"{key}\" is not a key that can be changed here"
                    )));
                }
                if !seen.finds_setting(&key) || !overlay.sets(&key) {
                    return Err(SettingsError::Invalid(format!(
                        "{key} already has the file's value"
                    )));
                }
                next = next.without(&key);
                self.keep_generations(&mut next, merged, version)?;
                // What is gone with its key leaves nothing to whoever, or
                // whatever, takes its name later.
                if let Some(id) = key.strip_prefix("services.") {
                    if service_in(&self.file, id).is_none() {
                        next.access.remove(&access_key("services", id));
                    }
                }
                if let Some(name) = key.strip_prefix("people.") {
                    let after = self.laid(&next)?;
                    let after = Roster::from_table(&after).map_err(SettingsError::Invalid)?;
                    if after.get(name).is_none() {
                        next.forget_grants(name);
                        next.forget_links(name);
                    }
                }
            }
            Edit::Network {
                resolvers,
                names,
                measure,
            } => {
                if resolvers.is_none() && names.is_none() && measure.is_none() {
                    return Err(SettingsError::Invalid(
                        "give resolvers, names or measure".into(),
                    ));
                }
                if measure.is_some() {
                    next.measure = measure;
                }
                if resolvers.is_some() {
                    next.resolvers = resolvers;
                }
                if names.is_some() {
                    next.names = names;
                }
            }
            Edit::Routes { index, route } => {
                next.routes = Some(edited_routes(merged, index, route)?);
            }
            Edit::RouteSwitch { kind, channels } => {
                let mut routes = routes_of(merged)?;
                let known: Vec<String> = merged
                    .get("comms")
                    .and_then(toml::Value::as_table)
                    .and_then(|comms| comms.get("channels"))
                    .and_then(toml::Value::as_table)
                    .map(|channels| channels.keys().cloned().collect())
                    .unwrap_or_default();
                if let Some(other) = channels.iter().find(|one| !known.contains(one)) {
                    return Err(SettingsError::Refused(Refusal {
                        field: "channels".into(),
                        message: format!(
                            "\"{}\" is not a channel of [comms.channels]",
                            other.escape_default()
                        ),
                    }));
                }
                for channel in &known {
                    // What already goes there, at whatever priority, stays as
                    // it is: only what is turned on or off is rewritten.
                    let on = channels.contains(channel);
                    let carried =
                        paapeos_core::comms::carried_from(&routes, kind, channel).is_some();
                    if on != carried {
                        routes = paapeos_core::comms::switched(&routes, kind, channel, on);
                    }
                }
                next.routes = Some(routes);
            }
            Edit::Interface {
                default_lang,
                theme,
                shell,
                sections,
            } => {
                if let Some(lang) = default_lang {
                    let parsed = Lang::parse(&lang).ok_or_else(|| Refusal {
                        field: "default_lang".into(),
                        message: "en, es or pt".into(),
                    })?;
                    next.default_lang = Some(parsed.code().to_string());
                }
                if let Some(theme) = theme {
                    if !settings::valid_theme(&theme) {
                        return Err(SettingsError::Refused(Refusal {
                            field: "theme".into(),
                            message: "auto or a built-in theme".into(),
                        }));
                    }
                    next.theme = Some(theme);
                }
                if shell.is_some() {
                    next.shell = shell;
                }
                for (id, layout) in sections {
                    let slot = next.sections.entry(id).or_default();
                    if layout.order.is_some() {
                        slot.order = layout.order;
                    }
                    if layout.hidden.is_some() {
                        slot.hidden = layout.hidden;
                    }
                }
            }
            Edit::Person {
                name,
                display,
                role,
                sees,
                accounts,
                new,
            } => {
                let roster = Roster::from_table(merged).map_err(SettingsError::Invalid)?;
                if !paapeos_core::credentials::valid_name(&name) {
                    return Err(person_refusal(
                        "name",
                        "1 to 64 letters, digits, - _ . (not starting with sso-)",
                    ));
                }
                let known = roster.get(&name).is_some();
                if new && known {
                    return Err(person_refusal("name", "a person already has this name"));
                }
                if new {
                    let credentials = self
                        .store
                        .get(&format!("{}{}", crate::credentials::NAME_PREFIX, name))
                        .await
                        .map_err(store_error)?;
                    if credentials.is_some() || self.signs_in_with_provider(&name).await? {
                        return Err(person_refusal(
                            "name",
                            "this name belongs to a credential or provider login",
                        ));
                    }
                }
                if !new && !known {
                    return Err(SettingsError::NotFound(format!("no person \"{name}\"")));
                }
                if new && role.is_none() {
                    return Err(person_refusal("role", "a new person needs a role"));
                }
                if let Some(role) = role {
                    if !role.for_people() {
                        return Err(person_refusal("role", "operator, viewer or member"));
                    }
                }
                // Older overlays only masked the former person's links with a
                // removal marker. Materialize those unlinks before reusing the name.
                if new && roster.removed(&name) {
                    let mut before = next.clone();
                    before.people.remove(&name);
                    let before = self.laid(&before)?;
                    self.preserve_unlinked_accounts(&mut next, &before, &name)?;
                }
                if new {
                    next.forget_grants(&name);
                    next.forget_links(&name);
                }
                let accounts = accounts
                    .map(|listed| account_addresses(&listed))
                    .transpose()?
                    // Those they have already, wherever they are listed, are
                    // not a change.
                    .filter(|listed| {
                        roster.get(&name).map(|person| &person.accounts) != Some(listed)
                            // Nor are those that do not fit the file kept.
                            || self
                                .left_out()
                                .iter()
                                .any(|one| one.key == settings::person_key(&name))
                    });
                let previous_role = roster.role(&name);
                let change = next.people.entry(name.clone()).or_default();
                if new {
                    // A name taken out before and given again starts anew,
                    // as another generation: the devices and credentials of
                    // the one before are not theirs (ADR 44).
                    *change = paapeos_core::settings::PersonChange {
                        generation: Some(version),
                        sees: Some(Vec::new()),
                        ..Default::default()
                    };
                }
                if let Some(display) = display {
                    let display = display.trim().to_string();
                    if display.is_empty() {
                        change.display = None;
                    } else if paapeos_core::roster::valid_display(&display) {
                        change.display = Some(display);
                    } else {
                        return Err(person_refusal(
                            "display",
                            "1 to 64 characters, none of them a control character",
                        ));
                    }
                }
                if role.is_some() {
                    if !new && role != previous_role {
                        change.access_generation = Some(version);
                    }
                    change.role = role;
                }
                if let Some(mut sees) = sees {
                    sees.sort();
                    sees.dedup();
                    change.sees = Some(sees);
                }
                if accounts.is_some() {
                    // None left, where the file gives none either, is as if
                    // none had been given: nothing of it is saved, and a
                    // server that knows no accounts opens the settings.
                    let from_file = self
                        .file
                        .get("people")
                        .and_then(|people| people.get(&name)?.get("accounts"));
                    change.accounts =
                        accounts.filter(|listed| !listed.is_empty() || from_file.is_some());
                }
            }
            Edit::RemovePerson { name } => {
                let roster = Roster::from_table(merged).map_err(SettingsError::Invalid)?;
                if roster.get(&name).is_none() {
                    return Err(SettingsError::NotFound(format!("no person \"{name}\"")));
                }
                next.people.insert(
                    name.clone(),
                    paapeos_core::settings::PersonChange {
                        removed: true,
                        ..Default::default()
                    },
                );
                next.forget_grants(&name);
                self.preserve_unlinked_accounts(&mut next, merged, &name)?;
            }
            Edit::Access {
                key,
                grant,
                agents,
                audience,
            } => {
                if !settings::known_key(&key) || !key.starts_with("access.") {
                    return Err(SettingsError::NotFound(format!(
                        "\"{key}\" is not something a rule can be about"
                    )));
                }
                if grant.is_none() && agents.is_none() {
                    return Err(SettingsError::Invalid(
                        "say who may do what, or whether agents may".into(),
                    ));
                }
                self.stands(&key)?;
                let roster = Roster::from_table(merged).map_err(SettingsError::Invalid)?;
                let mut rule =
                    rule_in(merged, &key).unwrap_or_else(|| rule_of_roles(&roster, audience));
                if let Some(GrantChange { person, may, only }) = grant {
                    let had = match &person {
                        Some(name) => rule.people.get(name),
                        None => rule.household.as_ref(),
                    };
                    if let Some(name) = &person {
                        let known = had.is_some()
                            || roster.get(name).is_some()
                            || self.signs_in_with_provider(name).await?;
                        if !known {
                            return Err(SettingsError::NotFound(format!("no person \"{name}\"")));
                        }
                    }
                    let only = match only {
                        _ if may == Level::None => Vec::new(),
                        Some(only) => only,
                        None => had.map(|grant| grant.only.clone()).unwrap_or_default(),
                    };
                    let grant = Grant { may, only };
                    match person {
                        // Written down also when it is none: they stay out
                        // when the household is let in.
                        Some(name) => {
                            rule.people.insert(name, grant);
                        }
                        None => rule.household = (may != Level::None).then_some(grant),
                    }
                }
                rule.agents = agents.unwrap_or(rule.agents);
                next.access.insert(key, rule);
            }
            Edit::Link {
                person,
                service,
                how,
                linked,
            } => {
                let roster = Roster::from_table(merged).map_err(SettingsError::Invalid)?;
                if roster.get(&person).is_none() {
                    return Err(SettingsError::NotFound(format!("no person \"{person}\"")));
                }
                check_id(&service)?;
                if there(&service) {
                    self.stands(&service_key(&service))?;
                }
                let current = service_in(merged, &service)
                    .filter(|_| there(&service))
                    .ok_or_else(|| SettingsError::NotFound(format!("no service \"{service}\"")))?;
                let mut options = current.options.clone();
                match (how, linked) {
                    (LinkKind::Owner, true) => {
                        options.insert("person".into(), toml::Value::String(person.clone()));
                    }
                    (LinkKind::Owner, false) => {
                        if options.get("person").and_then(toml::Value::as_str)
                            == Some(person.as_str())
                        {
                            options.remove("person");
                        }
                    }
                    (LinkKind::Reader, linked) => {
                        let mut readers: Vec<toml::Value> = options
                            .get("readers")
                            .and_then(toml::Value::as_array)
                            .cloned()
                            .unwrap_or_default();
                        readers.retain(|reader| reader.as_str() != Some(person.as_str()));
                        if linked {
                            readers.push(toml::Value::String(person.clone()));
                        }
                        if readers.is_empty() {
                            options.remove("readers");
                        } else {
                            options.insert("readers".into(), toml::Value::Array(readers));
                        }
                    }
                }
                if !linked {
                    settings::leave_rights(&mut options, &person);
                }
                let request = ServiceRequest {
                    id: service.clone(),
                    options: Some(options),
                    ..ServiceRequest::default()
                };
                let entry = request.entry(Some(&current))?;
                let from_file = service_in(&self.file, &service);
                check_files(&entry, from_file.as_ref(), &self.policy, &resolve)?;
                let change = next.services.entry(service).or_default();
                change.entry = Some(entry);
            }
            Edit::FromFile { person, key } => {
                let found: Vec<NamedInFile> = settings::named_in_file(&self.file, overlay, merged)
                    .into_iter()
                    .filter(|one| one.person == person && seen.finds_setting(&one.key))
                    .filter(|one| key.as_ref().is_none_or(|key| *key == one.key))
                    .collect();
                if found.is_empty() {
                    let at = key.map(|key| format!(" at {key}")).unwrap_or_default();
                    return Err(SettingsError::NotFound(format!(
                        "the file gives \"{person}\" nothing{at} that they do not have"
                    )));
                }
                // What cannot be given does not keep the rest from it: it is
                // still told afterwards, and says why when asked for alone.
                let (mut now, mut given, mut refused) = (merged.clone(), false, None);
                for one in found {
                    let mut with = next.clone();
                    let done = self.stands(&one.key).and_then(|()| {
                        settings::give_named(&self.file, &mut with, &now, &one)
                            .map_err(SettingsError::Invalid)
                    });
                    match done {
                        Ok(()) => {
                            next = with;
                            now = self.laid(&next)?;
                            given = true;
                        }
                        Err(why) => refused = refused.or(Some(why)),
                    }
                }
                if let Some(why) = refused.filter(|_| !given) {
                    return Err(why);
                }
            }
            Edit::Restore { version: to } => {
                let bytes = self
                    .store
                    .get(&history_key(to))
                    .await
                    .map_err(store_error)?
                    .ok_or_else(|| SettingsError::NotFound(format!("no version {to}")))?;
                let old: Version = serde_json::from_slice(&bytes)
                    .map_err(|error| SettingsError::Invalid(error.to_string()))?;
                next = old.overlay;
                // A grant of then is not for another person who has the
                // name now.
                let then = self.laid(&next)?;
                let then = Roster::from_table(&then).map_err(SettingsError::Invalid)?;
                let now = Roster::from_table(merged).map_err(SettingsError::Invalid)?;
                for person in now.people() {
                    let was = then.generation(&person.name);
                    if was != Some(person.generation) {
                        next.forget_grants(&person.name);
                        next.forget_links(&person.name);
                    }
                    // Nor are the accounts of then: whoever has the name now
                    // keeps their own.
                    if was.is_some_and(|was| was != person.generation) {
                        next.people.entry(person.name.clone()).or_default().accounts =
                            Some(person.accounts.clone());
                    }
                }
                self.keep_generations(&mut next, merged, version)?;
                self.keep_hidden(&mut next, overlay, merged, seen)?;
            }
        }
        Ok(next)
    }

    /// After going back to an older version: what is hidden from who asked
    /// (`seen` is what they see) stays as it is `now`, and what is gone and
    /// had a rule then does not come back, since that rule may have hidden
    /// it from them. Who administers the server puts everything back.
    fn keep_hidden(
        &self,
        next: &mut Overlay,
        now: &Overlay,
        merged: &toml::Table,
        seen: &Service,
    ) -> Result<(), SettingsError> {
        if !seen.is_a_view() && !asked_by_a_program() {
            return Ok(());
        }
        let gone = |id: &str| {
            service_in(merged, id).is_none()
                && !now.services.contains_key(id)
                && service_in(&self.file, id).is_none()
        };
        let then = self.laid(next)?;
        let kept = |id: &str| {
            let key = access_key("services", id);
            !seen.finds_setting(&service_key(id)) || (gone(id) && rule_in(&then, &key).is_some())
        };
        let ids: BTreeSet<String> = next
            .services
            .keys()
            .chain(now.services.keys())
            .cloned()
            .collect();
        for id in ids.into_iter().filter(|id| kept(id)) {
            match now.services.get(&id) {
                Some(change) => next.services.insert(id, change.clone()),
                None => next.services.remove(&id),
            };
        }
        let keys: BTreeSet<String> = next
            .access
            .keys()
            .chain(now.access.keys())
            .cloned()
            .collect();
        for key in keys {
            let service = key.strip_prefix("access.services.");
            if seen.finds_setting(&key) && !service.is_some_and(kept) {
                continue;
            }
            match now.access.get(&key) {
                Some(rule) => next.access.insert(key, rule.clone()),
                None => next.access.remove(&key),
            };
        }
        // Who went out with the older version leaves these rules too.
        let after = self.laid(next)?;
        let after = Roster::from_table(&after).map_err(SettingsError::Invalid)?;
        let before = Roster::from_table(merged).map_err(SettingsError::Invalid)?;
        for person in before.people() {
            if after.get(&person.name).is_none() {
                next.forget_grants(&person.name);
            }
        }
        Ok(())
    }

    /// Whether `name` is one the identity provider's people sign in with.
    async fn signs_in_with_provider(&self, name: &str) -> Result<bool, SettingsError> {
        let names = self.store.keys("sso/names/").await.map_err(store_error)?;
        Ok(names.iter().any(|key| key.rsplit('/').next() == Some(name)))
    }

    /// Persists the account changes a removal makes so replacing the marker
    /// with a new person cannot restore the removed person's links.
    fn preserve_unlinked_accounts(
        &self,
        next: &mut Overlay,
        before: &toml::Table,
        name: &str,
    ) -> Result<(), SettingsError> {
        // Those saved here first, also what does not run: disabled, or not
        // fitting the file. The file's are written here without them.
        next.forget_links(name);
        let after = self.laid(next)?;
        let services = before
            .get("services")
            .and_then(toml::Value::as_array)
            .into_iter()
            .flatten();
        for service in services {
            let Some(id) = service.get("id").and_then(toml::Value::as_str) else {
                continue;
            };
            if next.services.contains_key(id) {
                continue;
            }
            let Some(mut original) = service_in(before, id) else {
                continue;
            };
            let owner = original.options.get("person").and_then(toml::Value::as_str) == Some(name);
            let reader = original
                .options
                .get("readers")
                .and_then(toml::Value::as_array)
                .is_some_and(|readers| readers.iter().any(|reader| reader.as_str() == Some(name)));
            if !owner && !reader {
                continue;
            }
            let change = match service_in(&after, id) {
                Some(detached) => ServiceChange {
                    entry: Some(detached),
                    disabled: false,
                },
                None => {
                    settings::unlink(&mut original.options, name);
                    ServiceChange {
                        entry: Some(original),
                        disabled: true,
                    }
                }
            };
            next.services.insert(id.to_string(), change);
        }
        Ok(())
    }

    /// After going back to an older version or to the file's value: a
    /// person who is in the roster now keeps the generation they have, and
    /// one who comes back gets a new one, `version`. Going back never
    /// brings a generation of before, with its devices and credentials,
    /// back to life (ADR 44).
    fn keep_generations(
        &self,
        next: &mut Overlay,
        before: &toml::Table,
        version: u64,
    ) -> Result<(), SettingsError> {
        let now = Roster::from_table(before).map_err(SettingsError::Invalid)?;
        let after = self.laid(next)?;
        let after = Roster::from_table(&after).map_err(SettingsError::Invalid)?;
        for person in after.people() {
            let generation = now.generation(&person.name).unwrap_or(version);
            let access_generation = match now.get(&person.name) {
                Some(previous) if previous.role == person.role => previous.access_generation,
                _ => version,
            };
            if access_generation != person.access_generation {
                let entry = next.people.entry(person.name.clone()).or_default();
                entry.access_generation = Some(access_generation);
            }
            if generation != person.generation {
                let entry = next.people.entry(person.name.clone()).or_default();
                entry.generation = (generation != 0).then_some(generation);
            }
        }
        Ok(())
    }
}

mod place;
#[cfg(test)]
mod tests;
