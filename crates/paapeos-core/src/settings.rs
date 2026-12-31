//! Settings changed from paapeOS itself (ADR 30).
//!
//! The configuration file stays the operator's declared base, and paapeOS
//! never writes it. What an operator changes on the settings screens is an
//! [`Overlay`]: a typed record, kept in the state store, that [`merge`]
//! lays over the file's TOML before the result is read and checked exactly
//! as `paaped --check` reads the file. The overlay only has fields for the
//! keys listed in ADR 30; every other key (authentication, the listen
//! address, the state path, anything that runs a command or reads a file)
//! can only come from the file.
//!
//! What wins: for a key the overlay sets, the overlay; for every other key,
//! the file. A service is replaced whole, never field by field; a list
//! (`network.resolvers`, `network.names`, `comms.routes`) is replaced whole.
//!
//! # Examples
//!
//! ```
//! use paapeos_core::settings::{merge, view, Origin, Overlay};
//!
//! let file: toml::Table = toml::from_str("[server]\ndefault_lang = \"es\"\n").unwrap();
//! let mut overlay = Overlay::default();
//! assert_eq!(overlay.origin(&file, "server.default_lang"), Origin::File);
//! overlay.default_lang = Some("pt".into());
//! let merged = merge(&file, &overlay).unwrap();
//! assert_eq!(view(&merged)["server.default_lang"], "\"pt\"");
//! assert_eq!(overlay.origin(&file, "server.default_lang"), Origin::Here);
//! ```

use crate::access::Rule;
use crate::comms::Route;
use crate::config::{ResolverEntry, ServiceEntry};
use crate::sections::SectionDeclaration;
use crate::shell::launcher::Shelf;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

mod named;
mod settle;

pub use named::{
    file_service, give_named, leave_rights, named_in_file, opens_an_application, unlink,
    NamedInFile,
};
pub use settle::{fitting, settle, LeftOut, Settled};

/// One part of the settings screens.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    serde::Serialize,
    serde::Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum SettingsPart {
    /// The service registry.
    Services,
    /// The DNS servers and names compared, and the network services.
    Network,
    /// The certificates watched and the extra certificate authorities.
    Certificates,
    /// Who signs in: sessions, devices, credentials.
    People,
    /// The applications a reverse proxy asks this server about (ADR 85).
    SignIn,
    /// The routes of communications, and a test of each channel.
    Comms,
    /// What every interface starts from.
    Interface,
    /// The failures people reported (ADR 60).
    Reports,
    /// The versions saved, to go back to one.
    History,
    /// A part this build does not know, sent by a newer server.
    #[serde(other)]
    Unknown,
}

impl SettingsPart {
    /// Every part, in the order the screens list them.
    pub const ALL: [SettingsPart; 9] = [
        SettingsPart::Services,
        SettingsPart::Network,
        SettingsPart::Certificates,
        SettingsPart::People,
        SettingsPart::SignIn,
        SettingsPart::Comms,
        SettingsPart::Interface,
        SettingsPart::Reports,
        SettingsPart::History,
    ];

    /// Its name in addresses and the API.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            SettingsPart::Services => "services",
            SettingsPart::Network => "network",
            SettingsPart::Certificates => "certificates",
            SettingsPart::People => "people",
            SettingsPart::SignIn => "sign_in",
            SettingsPart::Comms => "comms",
            SettingsPart::Interface => "interface",
            SettingsPart::Reports => "reports",
            SettingsPart::History => "history",
            SettingsPart::Unknown => "unknown",
        }
    }

    /// The part of `slug`, when it is one.
    #[must_use]
    pub fn from_slug(slug: &str) -> Option<SettingsPart> {
        SettingsPart::ALL
            .into_iter()
            .find(|part| part.slug() == slug)
    }
}

/// How many earlier versions the history keeps.
pub const HISTORY_KEPT: usize = 100;

/// The value of `[interface] theme` that lets the reader's device decide
/// between light and dark.
pub const AUTO_THEME: &str = "auto";

/// The theme every interface starts from when `[interface] theme` is not
/// set (ADR 86).
pub const DEFAULT_THEME: &str = "cyberpunk";

/// Section ids that cannot be hidden: the overview is where everyone lands.
const ALWAYS_SHOWN: [&str; 1] = ["overview"];

/// `[interface]`: what every interface starts from. A person's own choice
/// of language and theme still wins for them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Interface {
    /// The default theme: `auto` or the id of a built-in theme of the shell
    /// (`light`, `dark`, `cyberpunk`...). [`Interface::default_theme`]
    /// answers the one in force.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
    /// The order and visibility of sections, by section id.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub sections: BTreeMap<String, SectionLayout>,
}

/// Where one section goes, and whether the navigation shows it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SectionLayout {
    /// Its place, instead of its declared `order`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<u32>,
    /// Left out of the navigation (its address still answers, to whom it
    /// is shown).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden: Option<bool>,
}

/// Whether `theme` names a theme every interface can start from.
#[must_use]
pub fn valid_theme(theme: &str) -> bool {
    theme == AUTO_THEME || crate::shell::theme::BUILT_IN_IDS.contains(&theme)
}

impl Interface {
    /// The id of the theme every page starts from: the one set, else
    /// [`DEFAULT_THEME`].
    #[must_use]
    pub fn default_theme(&self) -> &str {
        self.theme.as_deref().unwrap_or(DEFAULT_THEME)
    }

    /// Checks the theme and that every section named is a built-in or a
    /// declared one.
    ///
    /// # Errors
    ///
    /// A message naming the key.
    pub fn validate(&self, declared: &[SectionDeclaration]) -> Result<(), String> {
        if let Some(theme) = &self.theme {
            if !valid_theme(theme) {
                return Err(format!(
                    "interface.theme must be \"auto\" or one of {}",
                    crate::shell::theme::BUILT_IN_IDS.join(", ")
                ));
            }
        }
        let known: BTreeSet<String> = crate::sections::builtin()
            .iter()
            .chain(declared)
            .map(|section| section.id.as_str().to_string())
            // These may be there without being declared.
            .chain(crate::sections::IMPLICIT.map(str::to_string))
            .collect();
        for (id, layout) in &self.sections {
            if !known.contains(id) {
                return Err(format!(
                    "interface.sections.{id}: no built-in or declared section has this id"
                ));
            }
            if layout.hidden == Some(true) && ALWAYS_SHOWN.contains(&id.as_str()) {
                return Err(format!("interface.sections.{id}: it cannot be hidden"));
            }
            if layout.order.is_some_and(|order| order > 100_000) {
                return Err(format!(
                    "interface.sections.{id}.order must be at most 100000"
                ));
            }
        }
        Ok(())
    }

    /// Whether the section `id` is left out of the navigation.
    #[must_use]
    pub fn hidden(&self, id: &str) -> bool {
        self.sections
            .get(id)
            .and_then(|layout| layout.hidden)
            .unwrap_or(false)
    }

    /// The place given to the section `id`, when one is.
    #[must_use]
    pub fn order(&self, id: &str) -> Option<u32> {
        self.sections.get(id).and_then(|layout| layout.order)
    }
}

/// `[settings]`: what may be changed from paapeOS itself. File only: the
/// overlay has no field for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Policy {
    /// Whether overlay changes are taken. Off, the server runs on the file
    /// with roster changes applied, and the screens only read.
    pub enabled: bool,
    /// The directory whose files a `token_file` or `*_file` option set here
    /// may name. Unset (the default), only the reference the file already
    /// gives the same service may be given again.
    pub files_dir: Option<PathBuf>,
    /// Names of agents' and apps' credentials that may change settings.
    /// Empty: they may read them only.
    pub agents: Vec<String>,
}

impl Default for Policy {
    fn default() -> Policy {
        Policy {
            enabled: true,
            files_dir: None,
            agents: Vec::new(),
        }
    }
}

impl Policy {
    /// Checks that `files_dir` is an absolute path without `..`.
    ///
    /// # Errors
    ///
    /// A message naming the key.
    pub fn validate(&self) -> Result<(), String> {
        if let Some(dir) = &self.files_dir {
            if !dir.is_absolute() || dir.components().any(|c| c == Component::ParentDir) {
                return Err("settings.files_dir must be an absolute path without ..".to_string());
            }
        }
        Ok(())
    }
}

/// What the overlay says about one service.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceChange {
    /// The whole entry, when it was set here; `None` keeps the file's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<ServiceEntry>,
    /// Left out of the result, wherever it came from.
    #[serde(default)]
    pub disabled: bool,
}

/// The settings changed from paapeOS, laid over the file. Each field is a
/// key of the file; `None` (or absent) leaves the file's value.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Overlay {
    /// Services added, replaced or disabled, by id.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub services: BTreeMap<String, ServiceChange>,
    /// `network.resolvers`, whole.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolvers: Option<Vec<ResolverEntry>>,
    /// `network.names`, whole.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub names: Option<Vec<String>>,
    /// `network.measure`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measure: Option<bool>,
    /// `comms.routes`, whole. Channels, their secrets, users and quiet hours
    /// stay in the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routes: Option<Vec<Route>>,
    /// `server.default_lang`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_lang: Option<String>,
    /// `server.shell`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shell: Option<bool>,
    /// `interface.theme`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
    /// `interface.sections.<id>`, field by field.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub sections: BTreeMap<String, SectionLayout>,
    /// `people.<name>`: people added, changed or removed (ADR 44).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub people: BTreeMap<String, PersonChange>,
    /// The access rules set here, each whole, by key ([`access_key`],
    /// ADR 49).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub access: BTreeMap<String, Rule>,
}

/// What the overlay says about one person (ADR 44). Never a token or a
/// hash. Their accounts let in only who the identity provider says holds
/// one of them (ADR 84).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PersonChange {
    /// The name people read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<String>,
    /// Their role.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<crate::model::Role>,
    /// Exactly the sections, among those that name their readers, whose
    /// readers name them; `None` leaves the file's lists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sees: Option<Vec<String>>,
    /// Exactly their accounts at the identity provider (ADR 84); `None`
    /// leaves the file's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accounts: Option<Vec<String>>,
    /// Taken out of the roster, their token, their sections and their
    /// accounts with them.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub removed: bool,
    /// The generation Settings gave a person it added
    /// ([`crate::roster::PersonEntry::generation`]): the version of the
    /// settings that added them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generation: Option<u64>,
    /// Settings version that last changed this person's role.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access_generation: Option<u64>,
}

/// A key of the overlay for the person `name`.
#[must_use]
pub fn person_key(name: &str) -> String {
    format!("people.{name}")
}

/// The tables of `[access]`: services, installed apps, links and televisions.
pub const ACCESS_KINDS: [&str; 4] = ["services", "apps", "links", "televisions"];

/// The key of the access rule about `id`, in the table `kind`
/// ([`ACCESS_KINDS`]).
#[must_use]
pub fn access_key(kind: &str, id: &str) -> String {
    format!("access.{kind}.{id}")
}

/// The table and the id of an access rule's key, when it is one.
fn access_place(key: &str) -> Option<(&str, &str)> {
    let (kind, id) = key.strip_prefix("access.")?.split_once('.')?;
    let valid = match kind {
        "services" => id.len() <= 64 && crate::sections::is_slug(id),
        "apps" => crate::apps::AppId::new(id).is_ok(),
        "links" | "televisions" => id.len() <= 100 && crate::access::link_slug(id) == id,
        _ => false,
    };
    (valid && !id.is_empty()).then_some((kind, id))
}

/// The access rule `key` of `table`, when it has one.
#[must_use]
pub fn rule_in(table: &toml::Table, key: &str) -> Option<Rule> {
    let (kind, id) = access_place(key)?;
    let rule = table.get("access")?.get(kind)?.get(id)?;
    rule.clone().try_into().ok()
}

/// Whether `key` says something about a person: its value, and the key
/// itself, are for operator people only (ADR 44, 49).
#[must_use]
pub fn names_people(key: &str) -> bool {
    key.starts_with("people.") || key.starts_with("access.")
}

/// Where a value comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    /// Neither the file nor the overlay sets it.
    Default,
    /// The configuration file.
    File,
    /// Changed from paapeOS: the overlay.
    Here,
}

impl Origin {
    /// The origin as one word.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            Origin::Default => "default",
            Origin::File => "file",
            Origin::Here => "here",
        }
    }
}

/// One saved version of the overlay.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Version {
    /// 1 for the first save; 0 is the empty overlay nobody saved.
    pub version: u64,
    /// When, in unix seconds.
    pub at: u64,
    /// Who saved it.
    pub by: String,
    /// What changed, as keys.
    pub keys: Vec<String>,
    /// The overlay as saved.
    pub overlay: Overlay,
}

impl Version {
    /// The empty overlay at version 0.
    #[must_use]
    pub fn empty() -> Version {
        Version {
            version: 0,
            at: 0,
            by: String::new(),
            keys: Vec::new(),
            overlay: Overlay::default(),
        }
    }
}

/// A key of the overlay, as the screens, the history and the audit name it.
#[must_use]
pub fn service_key(id: &str) -> String {
    format!("services.{id}")
}

/// The keys the overlay may hold besides services and sections.
pub const SCALAR_KEYS: [&str; 7] = [
    "network.resolvers",
    "network.names",
    "network.measure",
    "server.default_lang",
    "server.shell",
    "interface.theme",
    "comms.routes",
];

impl Overlay {
    /// Whether it changes nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Overlay::default()
    }

    /// Only who lives here and who reaches what: what still applies when
    /// the rest does not, so that nothing taken away comes back.
    #[must_use]
    pub fn people_only(&self) -> Overlay {
        Overlay {
            people: self.people.clone(),
            access: self.access.clone(),
            ..Overlay::default()
        }
    }

    /// Takes the person `name` out of every rule set here.
    pub fn forget_grants(&mut self, name: &str) {
        for rule in self.access.values_mut() {
            rule.people.remove(name);
        }
    }

    /// Takes the person `name` out of every service set here, the disabled
    /// ones and those that do not fit the file included. One that named
    /// nobody else is nobody's, so it is disabled.
    pub fn forget_links(&mut self, name: &str) {
        for change in self.services.values_mut() {
            let Some(entry) = &mut change.entry else {
                continue;
            };
            let before = named::holds_somebody(&entry.options);
            unlink(&mut entry.options, name);
            change.disabled |= before && !named::holds_somebody(&entry.options);
        }
    }

    /// Every key the overlay sets, sorted.
    #[must_use]
    pub fn keys(&self) -> Vec<String> {
        let mut keys: Vec<String> = SCALAR_KEYS
            .iter()
            .filter(|key| self.sets(key))
            .map(|key| (*key).to_string())
            .chain(self.services.keys().map(|id| service_key(id)))
            .chain(
                self.sections
                    .keys()
                    .map(|id| format!("interface.sections.{id}")),
            )
            .chain(self.people.keys().map(|name| person_key(name)))
            .chain(self.access.keys().cloned())
            .collect();
        keys.sort();
        keys
    }

    /// Whether the overlay sets `key` (`services.<id>`,
    /// `interface.sections.<id>` or one of [`SCALAR_KEYS`]).
    #[must_use]
    pub fn sets(&self, key: &str) -> bool {
        if let Some(id) = key.strip_prefix("services.") {
            return self.services.contains_key(id);
        }
        if let Some(id) = key.strip_prefix("interface.sections.") {
            return self.sections.contains_key(id);
        }
        if let Some(name) = key.strip_prefix("people.") {
            return self.people.contains_key(name);
        }
        if key.starts_with("access.") {
            return self.access.contains_key(key);
        }
        match key {
            "network.resolvers" => self.resolvers.is_some(),
            "network.names" => self.names.is_some(),
            "network.measure" => self.measure.is_some(),
            "server.default_lang" => self.default_lang.is_some(),
            "server.shell" => self.shell.is_some(),
            "interface.theme" => self.theme.is_some(),
            "comms.routes" => self.routes.is_some(),
            _ => false,
        }
    }

    /// Where the value of `key` comes from, given the file's table.
    #[must_use]
    pub fn origin(&self, file: &toml::Table, key: &str) -> Origin {
        if self.sets(key) {
            Origin::Here
        } else if view(file).contains_key(key) {
            Origin::File
        } else {
            Origin::Default
        }
    }

    /// The overlay without `key`: back to the file's value.
    #[must_use]
    pub fn without(&self, key: &str) -> Overlay {
        let mut next = self.clone();
        if let Some(id) = key.strip_prefix("services.") {
            next.services.remove(id);
        } else if let Some(id) = key.strip_prefix("interface.sections.") {
            next.sections.remove(id);
        } else if let Some(name) = key.strip_prefix("people.") {
            next.people.remove(name);
        } else if key.starts_with("access.") {
            next.access.remove(key);
        } else {
            match key {
                "network.resolvers" => next.resolvers = None,
                "network.names" => next.names = None,
                "network.measure" => next.measure = None,
                "server.default_lang" => next.default_lang = None,
                "server.shell" => next.shell = None,
                "interface.theme" => next.theme = None,
                "comms.routes" => next.routes = None,
                _ => {}
            }
        }
        next
    }
}

/// Whether `key` is a key the overlay may hold.
#[must_use]
pub fn known_key(key: &str) -> bool {
    let id_after = |prefix: &str| {
        key.strip_prefix(prefix)
            .is_some_and(|id| !id.is_empty() && id.len() <= 64 && crate::sections::is_slug(id))
    };
    SCALAR_KEYS.contains(&key)
        || id_after("services.")
        || id_after("interface.sections.")
        || key
            .strip_prefix("people.")
            .is_some_and(crate::credentials::valid_name)
        || access_place(key).is_some()
}

fn table_mut<'a>(table: &'a mut toml::Table, key: &str) -> Result<&'a mut toml::Table, String> {
    let value = table
        .entry(key.to_string())
        .or_insert_with(|| toml::Value::Table(toml::Table::new()));
    value
        .as_table_mut()
        .ok_or_else(|| format!("[{key}] in the file is not a table"))
}

fn to_value<T: Serialize>(value: &T) -> Result<toml::Value, String> {
    toml::Value::try_from(value).map_err(|error| error.to_string())
}

/// Why a change of a service that nothing defines cannot be laid over the file.
fn no_such_service(id: &str) -> String {
    format!("services.{id}: no [[services]] entry of the file has this id")
}

/// Why a person cannot be said to read `section`.
fn no_such_section(name: &str, section: &str) -> String {
    format!("people.{name}.sees: no section \"{section}\" names its readers; its audience alone decides who sees it")
}

/// The file's table with `overlay` laid over it. The result is read and
/// checked afterwards, as the file alone would be.
///
/// # Errors
///
/// When the overlay disables a service neither it nor the file's
/// `[[services]]` defines, or the file's shape cannot take a key (a
/// `[server]` that is not a table).
pub fn merge(file: &toml::Table, overlay: &Overlay) -> Result<toml::Table, String> {
    let mut merged = file.clone();
    if !overlay.services.is_empty() {
        let mut seen = BTreeSet::new();
        let mut services: Vec<toml::Value> = Vec::new();
        if let Some(list) = file.get("services") {
            let list = list
                .as_array()
                .ok_or("services in the file is not a list of tables")?;
            for entry in list {
                let id = entry
                    .get("id")
                    .and_then(toml::Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                match overlay.services.get(&id) {
                    Some(change) if change.disabled => {}
                    Some(ServiceChange {
                        entry: Some(replacement),
                        ..
                    }) => services.push(to_value(replacement)?),
                    _ => services.push(entry.clone()),
                }
                seen.insert(id);
            }
        }
        for (id, change) in &overlay.services {
            if seen.contains(id) {
                continue;
            }
            match (&change.entry, change.disabled) {
                (Some(_), true) => {}
                (Some(entry), false) => services.push(to_value(entry)?),
                (None, _) => {
                    return Err(no_such_service(id));
                }
            }
        }
        merged.insert("services".to_string(), toml::Value::Array(services));
    }
    if let Some(resolvers) = &overlay.resolvers {
        table_mut(&mut merged, "network")?.insert("resolvers".into(), to_value(resolvers)?);
    }
    if let Some(names) = &overlay.names {
        table_mut(&mut merged, "network")?.insert("names".into(), to_value(names)?);
    }
    if let Some(measure) = overlay.measure {
        table_mut(&mut merged, "network")?.insert("measure".into(), toml::Value::Boolean(measure));
    }
    if let Some(routes) = &overlay.routes {
        table_mut(&mut merged, "comms")?.insert("routes".into(), to_value(routes)?);
    }
    if let Some(lang) = &overlay.default_lang {
        table_mut(&mut merged, "server")?.insert("default_lang".into(), to_value(lang)?);
    }
    if let Some(shell) = overlay.shell {
        table_mut(&mut merged, "server")?.insert("shell".into(), toml::Value::Boolean(shell));
    }
    if let Some(theme) = &overlay.theme {
        table_mut(&mut merged, "interface")?.insert("theme".into(), to_value(theme)?);
    }
    if !overlay.sections.is_empty() {
        let interface = table_mut(&mut merged, "interface")?;
        let sections = table_mut(interface, "sections")?;
        for (id, layout) in &overlay.sections {
            let section = table_mut(sections, id)?;
            if let Some(order) = layout.order {
                section.insert("order".into(), toml::Value::Integer(i64::from(order)));
            }
            if let Some(hidden) = layout.hidden {
                section.insert("hidden".into(), toml::Value::Boolean(hidden));
            }
        }
    }
    for (name, change) in &overlay.people {
        merge_person(&mut merged, name, change, &overlay.services)?;
    }
    // After the people, who take the grants of a former identity out of the
    // file's rules: a rule set here says who it means now.
    for (key, rule) in &overlay.access {
        let (kind, id) =
            access_place(key).ok_or_else(|| format!("{key}: not the key of an access rule"))?;
        table_mut(table_mut(&mut merged, "access")?, kind)?.insert(id.into(), to_value(rule)?);
    }
    named::close_applications(file, overlay, &mut merged)?;
    Ok(merged)
}

/// Lays one person's change over `merged` (ADR 44): their entry in
/// `[people]`, the sections whose readers name them, and, when they are
/// removed, every service's `person` and `readers` and every access rule.
fn merge_person(
    merged: &mut toml::Table,
    name: &str,
    change: &PersonChange,
    services_changed: &BTreeMap<String, ServiceChange>,
) -> Result<(), String> {
    let people = table_mut(merged, "people")?;
    let entry = table_mut(people, name)?;
    if change.removed {
        entry.clear();
        entry.insert("removed".into(), toml::Value::Boolean(true));
    } else {
        if let Some(role) = change.role {
            entry.insert("role".into(), to_value(&role)?);
        }
        if let Some(display) = &change.display {
            entry.insert("display".into(), to_value(display)?);
        }
        if let Some(accounts) = &change.accounts {
            entry.insert("accounts".into(), to_value(accounts)?);
        } else if change.generation.is_some_and(|generation| generation != 0) {
            // The accounts the file gives are those of the person who had
            // this name before: they never let that one in as this one.
            entry.remove("accounts");
        }
        if let Some(generation) = change.generation {
            entry.insert("generation".into(), to_value(&generation)?);
        }
        if let Some(generation) = change.access_generation {
            entry.insert("access_generation".into(), to_value(&generation)?);
        }
    }
    let sees: Option<BTreeSet<&str>> = if change.removed {
        Some(BTreeSet::new())
    } else {
        change
            .sees
            .as_ref()
            .map(|ids| ids.iter().map(String::as_str).collect())
    };
    if let Some(sees) = sees {
        let mut found = BTreeSet::new();
        if let Some(sections) = merged
            .get_mut("sections")
            .and_then(toml::Value::as_array_mut)
        {
            for section in sections {
                let id = section
                    .get("id")
                    .and_then(toml::Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let Some(readers) = section
                    .get_mut("readers")
                    .and_then(toml::Value::as_table_mut)
                else {
                    continue;
                };
                found.insert(id.clone());
                let list = readers
                    .entry("people")
                    .or_insert_with(|| toml::Value::Array(Vec::new()));
                let toml::Value::Array(list) = list else {
                    return Err(format!("sections.{id}.readers.people is not a list"));
                };
                list.retain(|person| person.as_str() != Some(name));
                if sees.contains(id.as_str()) {
                    list.push(toml::Value::String(name.to_string()));
                }
            }
        }
        if let Some(missing) = sees.iter().find(|id| !found.contains(**id)) {
            return Err(no_such_section(name, missing));
        }
    }
    if change.removed || change.generation.is_some_and(|generation| generation != 0) {
        if let Some(services) = merged
            .get_mut("services")
            .and_then(toml::Value::as_array_mut)
        {
            // An account that named nobody but them leaves with them: it
            // would otherwise belong to nobody, which its adapter refuses.
            services.retain_mut(|service| {
                // A new identity must never inherit a link declared in the file
                // for a former person. An explicit current service edit can link it.
                if !change.removed
                    && service
                        .get("id")
                        .and_then(toml::Value::as_str)
                        .and_then(|id| services_changed.get(id))
                        .is_some_and(|change| change.entry.is_some())
                {
                    return true;
                }
                let Some(options) = service
                    .get_mut("options")
                    .and_then(toml::Value::as_table_mut)
                else {
                    return true;
                };
                let before = named::holds_somebody(options);
                unlink(options, name);
                !before || named::holds_somebody(options)
            });
        }
        // Nor a grant (ADR 49). The rule stays, so what was private to them
        // is nobody's, not everyone's. What keeps the name out stays too:
        // without it a new person would get what everyone gets there.
        if let Some(access) = merged.get_mut("access").and_then(toml::Value::as_table_mut) {
            let rules = access
                .iter_mut()
                .filter_map(|(_, kind)| kind.as_table_mut())
                .flat_map(|kind| kind.iter_mut().filter_map(|(_, rule)| rule.as_table_mut()));
            for rule in rules {
                if let Some(people) = rule.get_mut("people").and_then(toml::Value::as_table_mut) {
                    if change.removed || !people.get(name).is_some_and(named::keeps_out) {
                        people.remove(name);
                    }
                }
            }
        }
    }
    Ok(())
}

/// Every key the overlay may hold that `table` defines, with its value as
/// one line of TOML: what the screens show, what a save compares, and what
/// the audit records as old and new. Paths and addresses only: the file and
/// the overlay hold no secret.
#[must_use]
pub fn view(table: &toml::Table) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    if let Some(list) = table.get("services").and_then(toml::Value::as_array) {
        for entry in list {
            if let Some(id) = entry.get("id").and_then(toml::Value::as_str) {
                out.insert(service_key(id), entry.to_string());
            }
        }
    }
    let at = |section: &str, key: &str| {
        table
            .get(section)
            .and_then(toml::Value::as_table)
            .and_then(|t| t.get(key))
    };
    for key in SCALAR_KEYS {
        let (section, name) = key.split_once('.').unwrap_or_default();
        if let Some(value) = at(section, name) {
            out.insert(key.to_string(), value.to_string());
        }
    }
    if let Some(sections) = at("interface", "sections").and_then(toml::Value::as_table) {
        for (id, layout) in sections {
            out.insert(format!("interface.sections.{id}"), layout.to_string());
        }
    }
    if let Ok(roster) = crate::roster::Roster::from_table(table) {
        for person in roster.people() {
            let mut line = toml::Table::new();
            line.insert(
                "role".into(),
                toml::Value::String(person.role.slug().into()),
            );
            if let Some(display) = &person.display {
                line.insert("display".into(), toml::Value::String(display.clone()));
            }
            if !person.accounts.is_empty() {
                line.insert(
                    "accounts".into(),
                    toml::Value::Array(
                        person
                            .accounts
                            .iter()
                            .cloned()
                            .map(toml::Value::String)
                            .collect(),
                    ),
                );
            }
            if !person.sees.is_empty() {
                line.insert(
                    "sees".into(),
                    toml::Value::Array(
                        person
                            .sees
                            .iter()
                            .cloned()
                            .map(toml::Value::String)
                            .collect(),
                    ),
                );
            }
            out.insert(
                person_key(&person.name),
                toml::Value::Table(line).to_string(),
            );
        }
    }
    for kind in ACCESS_KINDS {
        let rules = at("access", kind).and_then(toml::Value::as_table);
        for (id, written) in rules.into_iter().flatten() {
            let key = access_key(kind, id);
            // As a rule set here is written, so the same rule compares equal.
            let rule = rule_in(table, &key).and_then(|rule| to_value(&rule).ok());
            out.insert(key, rule.as_ref().unwrap_or(written).to_string());
        }
    }
    out
}

/// One key whose value a save changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Change {
    /// The key, such as `services.films` or `server.default_lang`.
    pub key: String,
    /// Its value before, as one line of TOML; absent when nothing set it.
    pub old: Option<String>,
    /// Its value after; absent when nothing sets it any more.
    pub new: Option<String>,
}

/// The keys whose value differs between two merged tables.
#[must_use]
pub fn changes(before: &toml::Table, after: &toml::Table) -> Vec<Change> {
    let (old, new) = (view(before), view(after));
    let keys: BTreeSet<&String> = old.keys().chain(new.keys()).collect();
    keys.into_iter()
        .filter(|key| old.get(*key) != new.get(*key))
        .map(|key| Change {
            key: key.clone(),
            old: old.get(key).cloned(),
            new: new.get(key).cloned(),
        })
        .collect()
}

/// Why a change is refused before anything is checked or written: the
/// field, and what is wrong.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{field}: {message}")]
pub struct Refusal {
    /// The field of the request, such as `token_file`.
    pub field: String,
    /// What is wrong, and what to do.
    pub message: String,
}

impl Refusal {
    fn new(field: impl Into<String>, message: impl Into<String>) -> Refusal {
        Refusal {
            field: field.into(),
            message: message.into(),
        }
    }
}

/// A change to one service, field by field: absent keeps the current
/// value, an empty text clears it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceRequest {
    /// The service's id.
    pub id: String,
    /// Its adapter; required for a new service.
    #[serde(default)]
    pub adapter: Option<String>,
    /// The name people read.
    #[serde(default)]
    pub name: Option<String>,
    /// Where it answers.
    #[serde(default)]
    pub url: Option<String>,
    /// The file holding its credential: a reference, never the secret.
    #[serde(default)]
    pub token_file: Option<String>,
    /// Where it runs, in the owner's words.
    #[serde(default)]
    pub runs_on: Option<String>,
    /// The group it is shown in among the apps.
    #[serde(default)]
    pub category: Option<String>,
    /// Where it stands in the launcher: `everyday`, `system`, `tools` or
    /// `hidden` (ADR 92).
    #[serde(default)]
    pub place: Option<String>,
    /// The path asked to learn whether it answers.
    #[serde(default)]
    pub health_path: Option<String>,
    /// The adapter's own options, whole.
    #[serde(default)]
    pub options: Option<toml::Table>,
    /// For a new service, the person who alone may use it; whoever adds it
    /// when absent (ADR 49). It is kept as an access rule, not in the entry.
    #[serde(default)]
    pub private_to: Option<String>,
}

/// The option keys that would hold a credential themselves: refused, as
/// in `[comms.channels]`.
const SECRET_KEYS: [&str; 5] = ["password", "token", "secret", "key", "api_key"];

/// The adapters that send a credential of the machine paapeOS runs on when
/// they are given none: given an address here, they need their own.
const IMPLICIT_CREDENTIAL: [&str; 1] = ["kubernetes"];

/// The credential files of an entry: `token_file` and every `*_file`
/// option, by field name.
#[must_use]
pub fn credential_files(entry: &ServiceEntry) -> BTreeMap<String, PathBuf> {
    let mut files = BTreeMap::new();
    if let Some(path) = &entry.token_file {
        files.insert("token_file".to_string(), path.clone());
    }
    for (key, value) in &entry.options {
        if key.ends_with("_file") {
            if let Some(path) = value.as_str() {
                files.insert(format!("options.{key}"), PathBuf::from(path));
            }
        }
    }
    files
}

fn given(text: Option<&String>, current: Option<&String>) -> Option<String> {
    match text {
        Some(text) if text.trim().is_empty() => None,
        Some(text) => Some(text.trim().to_string()),
        None => current.cloned(),
    }
}

impl ServiceRequest {
    /// The entry this request makes of `current` (the service as it is
    /// now, from the file or from here; `None` for a new one).
    ///
    /// # Errors
    ///
    /// A [`Refusal`] when a new service has no adapter, when an option
    /// would hold a secret itself, or when the address or the adapter of
    /// a service with a credential changes and the request does not give
    /// that credential's file again.
    pub fn entry(&self, current: Option<&ServiceEntry>) -> Result<ServiceEntry, Refusal> {
        let adapter = match (&self.adapter, current) {
            (Some(adapter), _) if !adapter.trim().is_empty() => adapter.trim().to_string(),
            (_, Some(current)) => current.adapter.clone(),
            _ => return Err(Refusal::new("adapter", "a new service needs its adapter")),
        };
        let options = match (&self.options, current) {
            (Some(options), _) => options.clone(),
            (None, Some(current)) => current.options.clone(),
            (None, None) => toml::Table::new(),
        };
        for key in options.keys() {
            if SECRET_KEYS.contains(&key.as_str()) {
                return Err(Refusal::new(
                    format!("options.{key}"),
                    "a secret is never written here: name a file that holds it (a *_file option)",
                ));
            }
        }
        let entry = ServiceEntry {
            id: self.id.clone(),
            adapter,
            name: given(self.name.as_ref(), current.and_then(|c| c.name.as_ref())),
            url: given(self.url.as_ref(), current.and_then(|c| c.url.as_ref())),
            token_file: match &self.token_file {
                Some(path) if path.trim().is_empty() => None,
                Some(path) => Some(PathBuf::from(path.trim())),
                None => current.and_then(|c| c.token_file.clone()),
            },
            runs_on: given(
                self.runs_on.as_ref(),
                current.and_then(|c| c.runs_on.as_ref()),
            ),
            category: given(
                self.category.as_ref(),
                current.and_then(|c| c.category.as_ref()),
            ),
            place: match self.place.as_deref().map(str::trim) {
                Some("") => None,
                Some(place) => {
                    let place = place.parse::<Shelf>();
                    Some(place.map_err(|why| Refusal::new("place", why.to_string()))?)
                }
                None => current.and_then(|c| c.place),
            },
            health_path: given(
                self.health_path.as_ref(),
                current.and_then(|c| c.health_path.as_ref()),
            ),
            options,
        };
        if let Some(current) = current {
            let moved = current.url != entry.url || current.adapter != entry.adapter;
            if moved {
                // A credential goes to the new address only when this very
                // request names it again.
                for field in credential_files(current).keys() {
                    let given_again = if field == "token_file" {
                        self.token_file.is_some()
                    } else {
                        let key = field.trim_start_matches("options.");
                        self.options.as_ref().is_some_and(|o| o.contains_key(key))
                    };
                    if !given_again {
                        return Err(Refusal::new(
                            field.clone(),
                            "the address or the adapter changes: give this file again to send its credential to the new address, or empty to send none",
                        ));
                    }
                }
            }
        }
        if IMPLICIT_CREDENTIAL.contains(&entry.adapter.as_str())
            && entry.url.is_some()
            && entry.token_file.is_none()
        {
            return Err(Refusal::new(
                "token_file",
                "with an address, this adapter needs its own token file: without one it would send the server's own credential",
            ));
        }
        Ok(entry)
    }
}

/// Checks every credential file `entry` names: each must be the one the
/// file gives the same service (`file_entry`), or a file inside
/// `policy.files_dir`. `resolve` resolves a path as the system would
/// (`..`, links); `None` when it does not exist.
///
/// # Errors
///
/// A [`Refusal`] naming the first field whose file is not allowed.
pub fn check_files(
    entry: &ServiceEntry,
    file_entry: Option<&ServiceEntry>,
    policy: &Policy,
    resolve: &dyn Fn(&Path) -> Option<PathBuf>,
) -> Result<(), Refusal> {
    let from_file = file_entry.map(credential_files).unwrap_or_default();
    for (field, path) in credential_files(entry) {
        if from_file.get(&field) == Some(&path) {
            continue;
        }
        let Some(dir) = &policy.files_dir else {
            return Err(Refusal::new(
                field,
                "only the file the configuration already gives this service may be named here; set [settings] files_dir to allow others",
            ));
        };
        if !path.is_absolute() {
            return Err(Refusal::new(field, "must be an absolute path"));
        }
        let inside = match (resolve(&path), resolve(dir)) {
            (Some(path), Some(dir)) => path.starts_with(&dir) && path != dir,
            _ => false,
        };
        if !inside {
            return Err(Refusal::new(
                field,
                format!(
                    "must be an existing file inside {} ([settings] files_dir)",
                    dir.display()
                ),
            ));
        }
    }
    Ok(())
}

/// A certificate as the Certificates screen shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Certificate {
    /// When it stops being valid, in unix seconds.
    pub not_after: Option<u64>,
    /// Whether this server trusts it (the public roots and `[http]
    /// extra_ca_files`); `None` when not known.
    pub trusted: Option<bool>,
    /// Why it could not be read.
    pub error: Option<String>,
}

/// Reads certificates: those a service presents, and those of the extra
/// certificate authorities (ADR 30). Read only.
#[crate::async_trait]
pub trait CertificateWatch: Send + Sync {
    /// The certificate the server at `url` (an `https` address) presents.
    async fn presented(&self, url: &str) -> Certificate;

    /// Each certificate of `[http] extra_ca_files`, by file.
    fn authorities(&self) -> Vec<(String, Certificate)>;
}

#[cfg(test)]
mod tests;
