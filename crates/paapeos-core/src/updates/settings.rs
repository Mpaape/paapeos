//! `[updates]`: the configuration of updates (ADR 34). Off by default;
//! read-only until `apply` is on; every outbound source off until named.

use super::index::{is_index_address, BY_HAND, PROJECT};
use super::version::Track;
use super::ItemRef;
use crate::sections::is_slug;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// `[updates]`.
///
/// # Examples
///
/// ```
/// use paapeos_core::config::Config;
///
/// let config = Config::from_toml("").unwrap();
/// assert!(!config.updates.enabled && !config.updates.apply);
/// assert!(!config.updates.sources.osv);
///
/// let config = Config::from_toml(
///     "[updates]\nenabled = true\n[updates.sources]\nregistries = true\nosv = true\n",
/// ).unwrap();
/// assert!(config.updates.enabled && config.updates.sources.osv);
/// assert_eq!(config.updates.window.start, "03:00");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct UpdatesSettings {
    /// Whether paapeOS looks at what is installed at all (read-only).
    pub enabled: bool,
    /// Whether it may change anything. A second switch, off by default.
    pub apply: bool,
    /// Hours between two scans.
    pub scan_hours: u64,
    /// Minutes an item has to be healthy again after a change.
    pub health_minutes: u64,
    /// Seconds a changed item must then stay healthy, with no container
    /// restarting, before the change counts as done.
    pub settle_seconds: u64,
    /// The monthly window.
    pub window: Window,
    /// The quiet nights, for what cannot wait.
    pub nights: Nights,
    /// Which outbound sources may be called.
    pub sources: Sources,
    /// Indexes of apps and programs that somebody else publishes (ADR 59).
    /// Nothing signs them.
    pub indexes: Vec<IndexEntry>,
    /// Hours between two looks at the indexes.
    pub index_hours: u64,
    /// Whether the server keeps the project's own Android client, at its own
    /// version, for the devices that have none yet (ADR 86). It needs
    /// `[state] path`, and neither `enabled` nor any source.
    pub keep_clients: bool,
    /// Registries that need a token, or speak plain HTTP.
    pub registries: Vec<RegistryEntry>,
    /// Rules per item pattern, the first that matches wins.
    pub rules: Vec<Rule>,
    /// Items declared in a git repository: changes are proposed there.
    pub managed: Vec<Managed>,
    /// Clusters whose workloads may be changed, and where.
    pub clusters: Vec<ClusterEntry>,
    /// Compose projects whose files may be changed, and where they are.
    pub compose: Vec<ComposeEntry>,
    /// How much of an image is read to list its packages.
    pub limits: Limits,
    /// The image paapeOS itself is published as, to compare the server's
    /// version with (`registry.example.org/paapeos`). None by default.
    pub self_image: Option<String>,
    /// The users of paapeOS who get the monthly summary and the alert for
    /// an exploited advisory that could not be fixed alone, through
    /// `[comms]`. None by default.
    pub notify: Vec<String>,
}

impl Default for UpdatesSettings {
    fn default() -> Self {
        UpdatesSettings {
            enabled: false,
            apply: false,
            scan_hours: 6,
            health_minutes: 10,
            settle_seconds: 120,
            window: Window::default(),
            nights: Nights::default(),
            sources: Sources::default(),
            indexes: Vec::new(),
            index_hours: 12,
            keep_clients: true,
            registries: Vec::new(),
            rules: Vec::new(),
            managed: Vec::new(),
            clusters: Vec::new(),
            compose: Vec::new(),
            limits: Limits::default(),
            self_image: None,
            notify: Vec::new(),
        }
    }
}

/// A day of the week.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Weekday {
    /// Monday.
    Mon,
    /// Tuesday.
    Tue,
    /// Wednesday.
    Wed,
    /// Thursday.
    Thu,
    /// Friday.
    Fri,
    /// Saturday.
    Sat,
    /// Sunday.
    Sun,
}

impl Weekday {
    /// Days after Monday.
    #[must_use]
    pub fn index(self) -> u64 {
        match self {
            Weekday::Mon => 0,
            Weekday::Tue => 1,
            Weekday::Wed => 2,
            Weekday::Thu => 3,
            Weekday::Fri => 4,
            Weekday::Sat => 5,
            Weekday::Sun => 6,
        }
    }

    /// The day `index` days after Monday (modulo 7).
    #[must_use]
    pub fn from_index(index: u64) -> Weekday {
        [
            Weekday::Mon,
            Weekday::Tue,
            Weekday::Wed,
            Weekday::Thu,
            Weekday::Fri,
            Weekday::Sat,
            Weekday::Sun,
        ][usize::try_from(index % 7).unwrap_or(0)]
    }

    /// Its name, as written in the configuration.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Weekday::Mon => "mon",
            Weekday::Tue => "tue",
            Weekday::Wed => "wed",
            Weekday::Thu => "thu",
            Weekday::Fri => "fri",
            Weekday::Sat => "sat",
            Weekday::Sun => "sun",
        }
    }
}

/// `[updates.window]`: once a month, the `week`-th `weekday` (5 is the
/// last), from `start` (UTC) for `hours`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct Window {
    /// Which one in the month: 1 to 4, or 5 for the last.
    pub week: u8,
    /// Which day.
    pub weekday: Weekday,
    /// When it starts, `HH:MM` in UTC.
    pub start: String,
    /// How long it lasts.
    pub hours: u8,
}

impl Default for Window {
    fn default() -> Self {
        Window {
            week: 1,
            weekday: Weekday::Sun,
            start: "03:00".to_string(),
            hours: 3,
        }
    }
}

/// `[updates.nights]`: every night from `start` to `end` (UTC), for what is
/// urgent.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct Nights {
    /// When they start, `HH:MM` in UTC.
    pub start: String,
    /// When they end, `HH:MM` in UTC.
    pub end: String,
}

impl Default for Nights {
    fn default() -> Self {
        Nights {
            start: "02:00".to_string(),
            end: "05:00".to_string(),
        }
    }
}

/// `[updates.sources]`: every outbound call is a switch, off by default.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct Sources {
    /// Ask the images' registries for newer tags and digests.
    pub registries: bool,
    /// Read the packages and libraries in images' layers (downloads them).
    pub image_contents: bool,
    /// Ask OSV.dev which advisories affect the packages found.
    pub osv: bool,
    /// Download CISA's catalogue of known exploited vulnerabilities.
    pub kev: bool,
    /// Ask FIRST's EPSS for the exploit prediction of each CVE.
    pub epss: bool,
    /// Read the project's index of apps and programs, from the release
    /// source.
    pub index: bool,
    /// The OSV API.
    pub osv_url: String,
    /// The KEV feed.
    pub kev_url: String,
    /// The EPSS API.
    pub epss_url: String,
}

impl Default for Sources {
    fn default() -> Self {
        Sources {
            registries: false,
            image_contents: false,
            osv: false,
            kev: false,
            epss: false,
            index: false,
            osv_url: "https://api.osv.dev".to_string(),
            kev_url: "https://www.cisa.gov/sites/default/files/feeds/known_exploited_vulnerabilities.json".to_string(),
            epss_url: "https://api.first.org/data/v1/epss".to_string(),
        }
    }
}

impl Sources {
    /// Whether any outbound source is on.
    #[must_use]
    pub fn any(&self) -> bool {
        self.registries || self.image_contents || self.osv || self.kev || self.epss || self.index
    }
}

/// `[[updates.indexes]]`: an index of apps and programs that somebody else
/// publishes.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct IndexEntry {
    /// The index's own id, as its file says it.
    pub id: String,
    /// Where its file is: `https://`, or `http://` to this computer.
    pub address: String,
}

/// `[[updates.registries]]`: one registry that needs more than anonymous
/// pulls over HTTPS.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RegistryEntry {
    /// Its host (and port), as image references name it.
    pub host: String,
    /// A file holding `user:password` or a bearer token for it.
    #[serde(default)]
    pub token_file: Option<PathBuf>,
    /// Speak plain HTTP to it (a registry on the lab's own network).
    #[serde(default)]
    pub allow_http: bool,
}

/// `[[updates.rules]]`: what applies to items whose reference matches
/// `pattern` (`*` for any run of characters).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    /// Which items, such as `image:cluster/db/*`.
    pub pattern: String,
    /// How far they follow newer versions.
    #[serde(default)]
    pub track: Option<Track>,
    /// Whether they are updated without a person.
    #[serde(default)]
    pub auto: Option<bool>,
    /// Whether a stateful item may be updated without a snapshot.
    #[serde(default)]
    pub without_snapshot: Option<bool>,
    /// Whether they are databases (never automatic), whatever the adapter
    /// recognised.
    #[serde(default)]
    pub database: Option<bool>,
}

/// `[[updates.managed]]`: items declared in a git repository. A change to
/// them is proposed there, never made in the cluster.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Managed {
    /// Which items.
    pub pattern: String,
    /// The `[[services]]` id of the code forge.
    pub forge: String,
    /// The repository, `owner/name`.
    pub repository: String,
    /// The file that declares the image, in the repository.
    pub path: String,
    /// The branch the change is proposed to.
    #[serde(default = "main")]
    pub branch: String,
}

fn main() -> String {
    "main".to_string()
}

/// `[[updates.clusters]]`: a cluster service whose workloads may be
/// changed, with its own credential and the namespaces it may change.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ClusterEntry {
    /// The `[[services]]` id of the cluster.
    pub service: String,
    /// The only namespaces changed.
    pub namespaces: Vec<String>,
    /// The token of the service account of the opt-in manifest.
    #[serde(default)]
    pub token_file: Option<PathBuf>,
    /// Whether the volume claims of a workload that keeps data are
    /// snapshotted before it is updated.
    #[serde(default = "yes")]
    pub snapshots: bool,
    /// The `VolumeSnapshotClass` asked for; the cluster's default when none.
    #[serde(default)]
    pub snapshot_class: Option<String>,
}

/// `[[updates.compose]]`: a Compose project whose files this server may
/// change, and whose services it may bring up again.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ComposeEntry {
    /// The `[[services]]` id of the engine it runs on.
    pub service: String,
    /// The project's name.
    pub project: String,
    /// Its files, in the order it is brought up with, by absolute path.
    pub files: Vec<PathBuf>,
    /// The engine its command is given, as `DOCKER_HOST` is written; the
    /// service's own address when none.
    #[serde(default)]
    pub engine: Option<String>,
}

fn yes() -> bool {
    true
}

/// `[updates.limits]`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct Limits {
    /// The largest layer read, in MiB.
    pub layer_mib: u64,
    /// The largest image read, in MiB.
    pub image_mib: u64,
    /// The largest file of an index downloaded, in MiB.
    pub file_mib: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            layer_mib: 512,
            image_mib: 2048,
            file_mib: 512,
        }
    }
}

/// Minutes after midnight of `HH:MM`.
#[must_use]
pub fn minutes(text: &str) -> Option<u64> {
    let (hours, minutes) = text.split_once(':')?;
    if hours.len() != 2 || minutes.len() != 2 {
        return None;
    }
    let hours: u64 = hours.parse().ok()?;
    let minutes: u64 = minutes.parse().ok()?;
    (hours < 24 && minutes < 60).then_some(hours * 60 + minutes)
}

impl UpdatesSettings {
    /// Checks what serde cannot.
    ///
    /// # Errors
    ///
    /// The first mistake, with the key named.
    pub fn validate(&self) -> Result<(), String> {
        let time = |key: &str, text: &str| {
            minutes(text)
                .map(|_| ())
                .ok_or_else(|| format!("[updates] {key} must be HH:MM, not \"{text}\""))
        };
        time("window.start", &self.window.start)?;
        time("nights.start", &self.nights.start)?;
        time("nights.end", &self.nights.end)?;
        if !(1..=5).contains(&self.window.week) {
            return Err("[updates.window] week must be 1 to 5 (5 is the last)".to_string());
        }
        if !(1..=24).contains(&self.window.hours) {
            return Err("[updates.window] hours must be 1 to 24".to_string());
        }
        if self.scan_hours == 0 || self.scan_hours > 24 * 7 {
            return Err("[updates] scan_hours must be 1 to 168".to_string());
        }
        if !(1..=120).contains(&self.health_minutes) {
            return Err("[updates] health_minutes must be 1 to 120".to_string());
        }
        if self.settle_seconds > 3600 {
            return Err("[updates] settle_seconds must be 0 to 3600".to_string());
        }
        if self.index_hours == 0 {
            return Err("[updates] index_hours must be at least 1".to_string());
        }
        let mut indexes = std::collections::BTreeSet::new();
        for index in &self.indexes {
            if !is_slug(&index.id) || index.id == PROJECT || index.id == BY_HAND {
                return Err(format!(
                    "[[updates.indexes]] id \"{}\" must be a slug other than {PROJECT}, which is the project's, and {BY_HAND}, which stands for what was installed by hand",
                    index.id
                ));
            }
            if !indexes.insert(index.id.as_str()) {
                return Err(format!("[[updates.indexes]] id \"{}\" repeats", index.id));
            }
            if !is_index_address(&index.address) {
                return Err(format!(
                    "[[updates.indexes]] {}: the address must be https:// (http:// only to this computer), without credentials",
                    index.id
                ));
            }
        }
        if self.apply && !self.enabled {
            return Err("[updates] apply needs enabled = true".to_string());
        }
        for url in [
            &self.sources.osv_url,
            &self.sources.kev_url,
            &self.sources.epss_url,
        ] {
            if !(url.starts_with("https://") || url.starts_with("http://")) {
                return Err(format!("[updates.sources] \"{url}\" is not an http(s) URL"));
            }
        }
        for rule in &self.rules {
            pattern("rules", &rule.pattern)?;
        }
        for managed in &self.managed {
            pattern("managed", &managed.pattern)?;
            let plain = |text: &str| {
                !text.is_empty()
                    && !text.contains("..")
                    && !text.starts_with('/')
                    && text
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/'))
            };
            if !plain(&managed.repository) || managed.repository.split('/').count() != 2 {
                return Err(format!(
                    "[[updates.managed]] repository \"{}\" must be owner/name",
                    managed.repository
                ));
            }
            if !plain(&managed.path) || !plain(&managed.branch) {
                return Err(format!(
                    "[[updates.managed]] path \"{}\" and branch \"{}\" must be plain relative names",
                    managed.path, managed.branch
                ));
            }
        }
        for cluster in &self.clusters {
            if cluster.namespaces.is_empty() {
                return Err(format!(
                    "[[updates.clusters]] {} lists no namespaces: list the ones it may change",
                    cluster.service
                ));
            }
            if let Some(bad) = cluster
                .namespaces
                .iter()
                .find(|n| !crate::model::WorkloadRef::is_cluster_name(n))
            {
                return Err(format!("[[updates.clusters]] \"{bad}\" is not a namespace"));
            }
            if let Some(bad) = cluster
                .snapshot_class
                .as_deref()
                .filter(|c| !crate::model::WorkloadRef::is_cluster_name(c))
            {
                return Err(format!(
                    "[[updates.clusters]] \"{bad}\" is not a snapshot class"
                ));
            }
        }
        let mut projects = std::collections::BTreeSet::new();
        for compose in &self.compose {
            let name = &compose.project;
            // As Compose itself names projects.
            if !name.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
                || !name
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_'))
            {
                return Err(format!(
                    "[[updates.compose]] \"{name}\" is not a project's name"
                ));
            }
            if !projects.insert((&compose.service, name)) {
                return Err(format!(
                    "[[updates.compose]] project \"{name}\" of {} repeats",
                    compose.service
                ));
            }
            if compose.files.is_empty() || compose.files.iter().any(|file| !file.has_root()) {
                return Err(format!(
                    "[[updates.compose]] {name}: files must list its files by absolute path"
                ));
            }
        }
        for registry in &self.registries {
            if registry.host.is_empty() || registry.host.contains('/') {
                return Err(format!(
                    "[[updates.registries]] host \"{}\" must be a host and port",
                    registry.host
                ));
            }
        }
        Ok(())
    }

    /// The first rule that matches `item`, merged over the defaults.
    #[must_use]
    pub fn rule_for(&self, item: &ItemRef) -> Rule {
        self.rules
            .iter()
            .find(|rule| item.matches(&rule.pattern))
            .cloned()
            .unwrap_or_default()
    }

    /// Where `item` is managed, when it is declared in git.
    #[must_use]
    pub fn managed_for(&self, item: &ItemRef) -> Option<&Managed> {
        self.managed.iter().find(|m| item.matches(&m.pattern))
    }

    /// Whether `scope` of `service` may be changed: a cluster's namespace,
    /// or an engine's Compose project.
    #[must_use]
    pub fn may_change(&self, service: &str, scope: &str) -> bool {
        self.clusters
            .iter()
            .any(|c| c.service == service && c.namespaces.iter().any(|n| n == scope))
            || self
                .compose
                .iter()
                .any(|c| c.service == service && c.project == scope)
    }
}

fn pattern(what: &str, pattern: &str) -> Result<(), String> {
    if pattern.is_empty()
        || pattern.len() > 300
        || pattern.chars().any(|c| c.is_control() || c == ' ')
    {
        return Err(format!(
            "[[updates.{what}]] pattern \"{pattern}\" must be an item reference, * for any run"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Result<UpdatesSettings, String> {
        let settings: UpdatesSettings = toml::from_str(text).map_err(|e| e.to_string())?;
        settings.validate().map(|()| settings)
    }

    #[test]
    fn defaults_are_off_and_valid() {
        let settings = read("").unwrap();
        assert_eq!(settings, UpdatesSettings::default());
        assert!(!settings.sources.any());
    }

    #[test]
    fn mistakes_are_refused() {
        assert!(read("apply = true\n").is_err());
        assert!(read("[window]\nstart = \"3:00\"\n").is_err());
        assert!(read("[window]\nweek = 6\n").is_err());
        assert!(read("[nights]\nend = \"25:00\"\n").is_err());
        assert!(read("[[clusters]]\nservice = \"c\"\nnamespaces = []\n").is_err());
        assert!(read("[[clusters]]\nservice = \"c\"\nnamespaces = [\"Web\"]\n").is_err());
        assert!(read(
            "[[clusters]]\nservice = \"c\"\nnamespaces = [\"web\"]\nsnapshot_class = \"\"\n"
        )
        .is_err());
        assert!(read(
            "[[managed]]\npattern = \"*\"\nforge = \"f\"\nrepository = \"../x\"\npath = \"a\"\n"
        )
        .is_err());
        assert!(read("unknown = 1\n").is_err());
    }

    #[test]
    fn indexes_are_named_once_and_read_safely() {
        let index = |id: &str, address: &str| {
            format!("[[indexes]]\nid = \"{id}\"\naddress = \"{address}\"\n")
        };
        let https = "https://example.org/index.json";
        let settings = read(&format!(
            "index_hours = 1\n[sources]\nindex = true\n{}{}[limits]\nfile_mib = 64\n",
            index("home", https),
            index("lab", "http://127.0.0.1:8080/index.json"),
        ))
        .unwrap();
        assert!(settings.sources.any());
        assert_eq!(settings.indexes.len(), 2);
        assert_eq!(settings.limits.file_mib, 64);
        let defaults = UpdatesSettings::default();
        assert!(!defaults.sources.index);
        assert_eq!((defaults.index_hours, defaults.limits.file_mib), (12, 512));

        for bad in [
            index("paapeos", https),
            index("Not A Slug", https),
            index("home", "http://192.0.2.10/index.json"),
            index("home", "https://user:secret@example.org/index.json"),
            index("home", "index.json"),
            index("home", https) + &index("home", https),
            "index_hours = 0\n".to_string(),
        ] {
            assert!(read(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn rules_and_clusters_are_found() {
        let settings = read(
            "enabled = true\n[[rules]]\npattern = \"image:cluster/db/*\"\ntrack = \"minor\"\nauto = false\n\
             [[clusters]]\nservice = \"cluster\"\nnamespaces = [\"web\"]\n",
        )
        .unwrap();
        let db: ItemRef = "image:cluster/db/main/pg".parse().unwrap();
        let web: ItemRef = "image:cluster/web/site/app".parse().unwrap();
        assert_eq!(settings.rule_for(&db).track, Some(Track::Minor));
        assert_eq!(settings.rule_for(&web), Rule::default());
        assert!(settings.clusters[0].snapshots, "on unless switched off");
        assert_eq!(settings.clusters[0].snapshot_class, None);
        assert!(settings.may_change("cluster", "web"));
        assert!(!settings.may_change("cluster", "db"));
        assert!(!settings.may_change("other", "web"));
    }

    #[test]
    fn compose_projects_name_their_files() {
        let entry = |project: &str, files: &str| {
            format!("[[compose]]\nservice = \"nas\"\nproject = \"{project}\"\nfiles = {files}\n")
        };
        let good = entry("shop", "[\"/srv/shop/compose.yaml\"]");
        let settings = read(&good).unwrap();
        assert!(settings.may_change("nas", "shop"));
        assert!(!settings.may_change("nas", "other") && !settings.may_change("other", "shop"));
        for bad in [
            entry("shop", "[]"),
            entry("shop", "[\"compose.yaml\"]"),
            entry("Shop", "[\"/srv/shop/compose.yaml\"]"),
            entry("-p", "[\"/srv/shop/compose.yaml\"]"),
            entry("", "[\"/srv/shop/compose.yaml\"]"),
            good.clone() + &good,
        ] {
            assert!(read(&bad).is_err(), "{bad}");
        }
    }
}
