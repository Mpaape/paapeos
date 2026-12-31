//! The domain model: what paapeOS knows about a homelab.
//!
//! Every type here is plain data that providers fill in and use cases read.
//! All of them serialize to the JSON the API serves and deserialize back, so
//! a client in Rust reads the API into these same types.
//!
//! Quantities carry their unit in the field name (`_bytes`, `_percent`,
//! `_ms`); sizes are whole bytes in `u64`, percentages are `f64` from 0 to
//! 100. Timestamps are RFC 3339 text, as the providers give them.

use crate::presentation::ui::{
    DISK_TEMPERATURE_ATTENTION, DISK_TEMPERATURE_FAILURE, DISK_TEMPERATURE_MARK,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// How something is doing.
///
/// Exhaustive on purpose: every screen colours these four states, and a new
/// one must be handled everywhere.
///
/// # Examples
///
/// ```
/// use paapeos_core::model::Health;
///
/// assert_eq!(Health::Up.worst(Health::Degraded), Health::Degraded);
/// assert_eq!(Health::Down.slug(), "down");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Health {
    /// Working as expected.
    Up,
    /// Working, but not fully: some replicas, some checks.
    Degraded,
    /// Not working.
    Down,
    /// Nothing says either way.
    Unknown,
}

impl Health {
    fn rank(self) -> u8 {
        match self {
            Health::Up => 0,
            Health::Unknown => 1,
            Health::Degraded => 2,
            Health::Down => 3,
        }
    }

    /// The worse of two states. `Unknown` is worse than `Up` and better
    /// than `Degraded`.
    #[must_use]
    pub fn worst(self, other: Health) -> Health {
        if other.rank() > self.rank() {
            other
        } else {
            self
        }
    }

    /// The state's name in the JSON API and in CSS classes.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            Health::Up => "up",
            Health::Degraded => "degraded",
            Health::Down => "down",
            Health::Unknown => "unknown",
        }
    }
}

/// The modules of paapeOS. Each one is a screen and a JSON endpoint.
///
/// Exhaustive on purpose: a new module needs a use case, a page and an MCP
/// tool, and the compiler points at every place that must learn it.
///
/// # Examples
///
/// ```
/// use paapeos_core::model::Module;
///
/// assert_eq!(Module::from_slug("ml"), Some(Module::Ml));
/// assert_eq!(Module::Ml.slug(), "ml");
/// assert_eq!(Module::from_slug("nope"), None);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Module {
    /// Overall health and what needs attention.
    Overview,
    /// Every web app, with whether it answers.
    Apps,
    /// Media libraries and what is playing.
    Media,
    /// Repositories on the code hosts.
    Code,
    /// AI agents and the workloads that run them.
    Agents,
    /// Machines, cluster nodes and workloads.
    Infra,
    /// The machine pool: the machines that joined it to run tasks, and the
    /// tasks the scheduler places on them.
    Pool,
    /// Filesystems and replicated volumes.
    Storage,
    /// Every name, as each DNS server resolves it.
    Network,
    /// Who may reach each service, and the certificates the house trusts
    /// (ADR 33).
    Security,
    /// Ports, bandwidth, speed tests and network health checks.
    Networking,
    /// Firing alerts and health checks.
    Monitoring,
    /// Machine-learning models.
    Ml,
    /// The password vault's status.
    Vault,
    /// The service registry: every service and whether it answers.
    Services,
}

impl Module {
    /// Who sees the module's built-in screen (ADR 22): viewers, for every
    /// module, since each shows the lab's machinery. Members see the
    /// sections the owner declares for them instead.
    #[must_use]
    pub fn audience(self) -> Audience {
        Audience::Viewer
    }

    /// Every module, in navigation order.
    pub const ALL: [Module; 15] = [
        Module::Overview,
        Module::Apps,
        Module::Media,
        Module::Code,
        Module::Agents,
        Module::Infra,
        Module::Pool,
        Module::Storage,
        Module::Network,
        Module::Networking,
        Module::Security,
        Module::Monitoring,
        Module::Ml,
        Module::Vault,
        Module::Services,
    ];

    /// The module's name in the JSON API, in URLs and in MCP tools.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            Module::Overview => "overview",
            Module::Apps => "apps",
            Module::Media => "media",
            Module::Code => "code",
            Module::Agents => "agents",
            Module::Network => "network",
            Module::Security => "security",
            Module::Networking => "networking",
            Module::Infra => "infra",
            Module::Pool => "pool",
            Module::Storage => "storage",
            Module::Monitoring => "monitoring",
            Module::Ml => "ml",
            Module::Vault => "vault",
            Module::Services => "services",
        }
    }

    /// The module with this slug, if any.
    #[must_use]
    pub fn from_slug(slug: &str) -> Option<Module> {
        Module::ALL.into_iter().find(|module| module.slug() == slug)
    }
}

/// A physical or virtual machine that reports system metrics.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Machine {
    /// Its host name, or its metrics address when it reports none.
    pub name: String,
    /// The address its metrics are read from, such as `10.0.0.11:9100`.
    pub instance: String,
    /// Whether its metrics were read on the last scrape.
    pub up: bool,
    /// Processor use, from 0 to 100.
    pub cpu_percent: Option<f64>,
    /// Memory in use, from 0 to 100.
    pub memory_percent: Option<f64>,
    /// Total memory.
    pub memory_total_bytes: Option<u64>,
    /// Free space on the root filesystem.
    pub root_avail_bytes: Option<u64>,
    /// Size of the root filesystem.
    pub root_size_bytes: Option<u64>,
}

impl Machine {
    /// What its metrics reading says: `Up` when it was read with measures,
    /// `Down` when it was listed without a scrape, and `Unknown` when it
    /// answered without any measure.
    #[must_use]
    pub fn reading_health(&self) -> Health {
        if !self.up {
            return Health::Down;
        }
        let finite = |value: Option<f64>| value.is_some_and(f64::is_finite);
        let disk = self
            .root_size_bytes
            .is_some_and(|size| size > 0)
            .then_some(self.root_avail_bytes)
            .flatten()
            .is_some();
        if finite(self.cpu_percent) || finite(self.memory_percent) || disk {
            Health::Up
        } else {
            Health::Unknown
        }
    }
}

/// How old the last reading of a machine may be and still count as now.
pub const MACHINE_READING_STANDS: u64 = 15 * 60;

/// What every source says about one machine, to decide its state once.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MachineFacts {
    /// What the metrics monitor says: `Some(Health::Up)` for a fresh reading,
    /// `Some(Health::Down)` when it lists the machine without a reading,
    /// `Some(Health::Unknown)` when it answered without measures, and `None`
    /// when no monitor lists it.
    pub monitor: Option<Health>,
    /// What the cluster says of its node: `Some(true)` when ready,
    /// `Some(false)` when not ready, and `None` when no cluster lists it.
    pub node: Option<bool>,
    /// How the agent of the pool reaches it, when it joined one.
    pub agent: Option<crate::pool::Connectivity>,
    /// Seconds since the last measurement was taken, when one is kept.
    pub reading_age: Option<u64>,
}

/// The one state of a machine, wherever it is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MachineState {
    /// How the machine is doing.
    pub health: Health,
    /// It is up, and its measures are missing or too old.
    pub unmeasured: bool,
    /// Seconds since the last reading, when that is what is missing.
    pub since: Option<u64>,
}

/// Decides the state of a machine from what every source knows of it.
///
/// A reading that is missing says nothing against a machine that the cluster
/// or its agent says is up: it is then up, with its measures missing. One
/// that no source says is up, and one that a source says is down, is down;
/// one that only a stale agent still reports is degraded.
///
/// # Examples
///
/// ```
/// use paapeos_core::model::{machine_state, Health, MachineFacts};
/// use paapeos_core::pool::Connectivity;
///
/// let state = machine_state(MachineFacts {
///     monitor: Some(Health::Down),
///     node: Some(true),
///     agent: Some(Connectivity::Online),
///     reading_age: Some(600),
/// });
/// assert_eq!(state.health, Health::Up);
/// assert!(state.unmeasured);
/// assert_eq!(state.since, Some(600));
/// ```
#[must_use]
pub fn machine_state(facts: MachineFacts) -> MachineState {
    let monitor_fresh = facts.monitor == Some(Health::Up)
        && facts
            .reading_age
            .is_none_or(|age| age <= MACHINE_READING_STANDS);
    let up = monitor_fresh
        || facts.node == Some(true)
        || facts.agent == Some(crate::pool::Connectivity::Online);
    if up {
        return MachineState {
            health: Health::Up,
            unmeasured: !monitor_fresh,
            since: if monitor_fresh {
                None
            } else {
                facts.reading_age
            },
        };
    }
    if facts.agent == Some(crate::pool::Connectivity::Stale) {
        return MachineState {
            health: Health::Degraded,
            unmeasured: false,
            since: facts.reading_age,
        };
    }
    let down = facts.monitor == Some(Health::Down)
        || facts.node == Some(false)
        || facts.agent == Some(crate::pool::Connectivity::Offline);
    MachineState {
        health: if down { Health::Down } else { Health::Unknown },
        unmeasured: false,
        since: facts.reading_age,
    }
}

/// A mounted filesystem of a machine. The datasets of a ZFS pool are one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Filesystem {
    /// The name of the machine it is mounted on.
    pub machine: String,
    /// Where it is mounted.
    pub mountpoint: String,
    /// Its type, such as `ext4` or `zfs`.
    pub fstype: String,
    /// Its size.
    pub size_bytes: u64,
    /// Space still free.
    pub avail_bytes: u64,
}

/// An alert that is firing.
///
/// Its words were written by its source when it began: how long it lasts is
/// counted from [`since`](Alert::since), never read from them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Alert {
    /// The alert's name, such as `NodeDown`.
    pub name: String,
    /// Its severity in the alert manager's own words, such as `critical`.
    pub severity: String,
    /// One sentence on what is wrong. The kernel takes the durations out of
    /// it before anybody is given it: they were true when it began.
    pub summary: String,
    /// When it started firing, RFC 3339.
    pub since: String,
    /// Every label of the alert.
    pub labels: BTreeMap<String, String>,
    /// What stopped or is wrong, by the name people know it by, when the
    /// labels say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    /// The source's own sentence, as it was when the alert began, when it
    /// tells a duration that [`summary`](Alert::summary) leaves out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wrote: Option<String>,
    /// What names it in `attention_stop`; empty from an older server.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
}

/// An alert whose source no longer answers: nobody knows whether it still
/// fires or is over.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LostAlert {
    /// The alert as it was last read.
    pub alert: Alert,
    /// The `[[services]]` id of its source.
    pub source: String,
    /// When its source last answered, RFC 3339: not known since then.
    pub known_until: String,
}

/// Something an operator said was stopped on purpose: it does not alarm.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct OnPurpose {
    /// What names it in `attention_resume`.
    pub id: String,
    /// What it is, by the name people know it by.
    pub title: String,
    /// Who said so.
    pub by: String,
    /// When, RFC 3339.
    pub at: String,
    /// Until when, RFC 3339; `None` until it comes back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
}

/// One health check, as reported by a health-check provider.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Check {
    /// The group the check belongs to.
    pub group: String,
    /// The check's name.
    pub name: String,
    /// Whether its last run passed.
    pub healthy: bool,
    /// How long the checked service took to answer.
    pub response_ms: Option<u64>,
    /// When it last ran, RFC 3339.
    pub checked_at: Option<String>,
    /// How often it runs, in seconds, when its runs say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub every_seconds: Option<u64>,
}

impl Check {
    /// How long ago it last ran, in seconds, when that is over two of its
    /// periods at `now`: what it said is then not known to be so any more.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::model::Check;
    ///
    /// let check = Check {
    ///     group: "media".into(),
    ///     name: "films".into(),
    ///     healthy: true,
    ///     response_ms: None,
    ///     checked_at: Some("2027-01-01T00:00:00Z".into()),
    ///     every_seconds: Some(60),
    /// };
    /// assert_eq!(check.old(1_798_761_600 + 120), None);
    /// assert_eq!(check.old(1_798_761_600 + 600), Some(600));
    /// ```
    #[must_use]
    pub fn old(&self, now: u64) -> Option<u64> {
        let every = self.every_seconds?;
        let age = now.saturating_sub(time::unix(self.checked_at.as_deref()?)?);
        (age > every.saturating_mul(2).saturating_add(60)).then_some(age)
    }
}

/// What is known of a service from the registry, monitoring and its workload.
#[derive(Debug, Clone, Copy)]
pub struct ServiceFacts<'a> {
    /// What the registry's own probe found; `None` when it has no probe.
    pub reading: Option<Health>,
    /// The health check of monitoring that is this service, when there is one.
    pub check: Option<&'a Check>,
    /// The workload that runs the service, when one is known.
    pub workload: Option<&'a Workload>,
    /// Now, in seconds since 1970, UTC.
    pub now: u64,
}

/// The one state of a service, wherever it is shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceState {
    /// How the service is doing.
    pub health: Health,
    /// Whether any source checked it at all.
    pub checked: bool,
    /// When the source it rests on was last read, RFC 3339, when it says.
    pub checked_at: Option<String>,
    /// Seconds since that reading is too old to speak of now.
    pub since: Option<u64>,
}

/// Decides the state of a service from its reading, its monitor check and its
/// workload. A fresh check of monitoring is the same state that monitoring
/// shows; without one the registry's reading and then the workload speak.
///
/// # Examples
///
/// ```
/// use paapeos_core::model::{service_state, Check, Health, ServiceFacts};
///
/// let check = Check {
///     group: "apps".into(),
///     name: "bazarr".into(),
///     healthy: true,
///     response_ms: Some(12),
///     checked_at: Some("2027-01-01T00:00:00Z".into()),
///     every_seconds: Some(60),
/// };
/// let state = service_state(ServiceFacts {
///     reading: Some(Health::Unknown),
///     check: Some(&check),
///     workload: None,
///     now: 1_798_761_600 + 30,
/// });
/// assert_eq!(state.health, Health::Up);
/// assert!(state.checked);
/// ```
#[must_use]
pub fn service_state(facts: ServiceFacts<'_>) -> ServiceState {
    if let Some(check) = facts.check {
        let checked_at = check.checked_at.clone();
        if let Some(since) = check.old(facts.now) {
            return ServiceState {
                health: Health::Unknown,
                checked: true,
                checked_at,
                since: Some(since),
            };
        }
        return ServiceState {
            health: if check.healthy {
                Health::Up
            } else {
                Health::Down
            },
            checked: true,
            checked_at,
            since: None,
        };
    }
    if let Some(reading) = facts.reading.filter(|health| *health != Health::Unknown) {
        return ServiceState {
            health: reading,
            checked: true,
            checked_at: None,
            since: None,
        };
    }
    if let Some(workload) = facts.workload {
        let health = workload.health();
        if health != Health::Unknown {
            return ServiceState {
                health,
                checked: true,
                checked_at: None,
                since: None,
            };
        }
    }
    ServiceState {
        health: Health::Unknown,
        checked: false,
        checked_at: None,
        since: None,
    }
}

/// A node of the container cluster.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClusterNode {
    /// The node's name.
    pub name: String,
    /// Whether the cluster reports it ready.
    pub ready: bool,
    /// Its roles, such as `control-plane`.
    pub roles: Vec<String>,
    /// The version of the cluster software it runs.
    pub version: String,
}

pub use crate::workload::{
    Workload, WorkloadKind, WorkloadKindError, WorkloadMemory, WorkloadRef, WorkloadRefError,
    WorkloadVerb,
};

/// A job the cluster runs on a schedule, such as a backup (a Kubernetes
/// `CronJob`).
///
/// Timestamps are RFC 3339 in UTC, as the cluster writes them, so they
/// compare as text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduledJob {
    /// Its namespace.
    pub namespace: String,
    /// Its name.
    pub name: String,
    /// When it runs, in cron syntax, such as `0 3 * * *`.
    pub schedule: String,
    /// Whether it is paused: no new run starts.
    pub suspended: bool,
    /// Runs going on now.
    pub active: u64,
    /// When a run last started.
    pub last_schedule: Option<String>,
    /// When a run last finished well.
    pub last_success: Option<String>,
    /// When a run last failed, if one of its failed runs is still kept.
    pub last_failure: Option<String>,
    /// Its labels, as the cluster wrote them.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub labels: BTreeMap<String, String>,
}

impl ScheduledJob {
    /// Down when its latest finished run failed, up when it succeeded,
    /// unknown when it is suspended or has not finished a run yet.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::model::{Health, ScheduledJob};
    ///
    /// let mut backup = ScheduledJob {
    ///     namespace: "db".into(),
    ///     name: "backup".into(),
    ///     schedule: "0 3 * * *".into(),
    ///     suspended: false,
    ///     active: 0,
    ///     last_schedule: Some("2026-01-02T03:00:00Z".into()),
    ///     last_success: Some("2026-01-01T03:01:10Z".into()),
    ///     last_failure: Some("2026-01-02T03:00:40Z".into()),
    ///     labels: Default::default(),
    /// };
    /// assert_eq!(backup.health(), Health::Down);
    /// backup.last_success = Some("2026-01-03T03:01:00Z".into());
    /// assert_eq!(backup.health(), Health::Up);
    /// ```
    #[must_use]
    pub fn health(&self) -> Health {
        if self.suspended {
            return Health::Unknown;
        }
        match (&self.last_success, &self.last_failure) {
            (Some(success), Some(failure)) if failure > success => Health::Down,
            (None, Some(_)) => Health::Down,
            (Some(_), _) => Health::Up,
            (None, None) => Health::Unknown,
        }
    }

    /// Whether its name or one of its labels says it copies data.
    #[must_use]
    pub fn is_backup(&self) -> bool {
        crate::service::says_backup(&self.name)
            || self.labels.iter().any(|(key, value)| {
                crate::service::says_backup(key) || crate::service::says_backup(value)
            })
    }

    /// How many seconds pass between two runs, when its schedule says.
    #[must_use]
    pub fn every_seconds(&self) -> Option<u64> {
        crate::cron::parse(&self.schedule).period_seconds()
    }

    /// The machine it copies, when a label names one or its name names one
    /// of `machines`.
    #[must_use]
    pub fn machine(&self, machines: &[String]) -> Option<String> {
        for key in [
            "machine",
            "node",
            "host",
            "hostname",
            "target",
            "backup-of",
            "kubernetes.io/hostname",
        ] {
            if let Some(value) = self
                .labels
                .get(key)
                .filter(|value| !value.trim().is_empty())
            {
                return Some(value.trim().to_string());
            }
        }
        let labels: Vec<&str> = self.labels.values().map(String::as_str).collect();
        let names_one = |text: &str, machine: &str| {
            let text = text.to_lowercase();
            let needle = machine.to_lowercase();
            !needle.is_empty()
                && text.match_indices(&needle).any(|(at, _)| {
                    let before = text[..at].chars().next_back();
                    let after = text[at + needle.len()..].chars().next();
                    before.is_none_or(|c| !c.is_ascii_alphanumeric())
                        && after.is_none_or(|c| !c.is_ascii_alphanumeric())
                })
        };
        machines.iter().find_map(|machine| {
            (names_one(&self.name, machine) || labels.iter().any(|label| names_one(label, machine)))
                .then(|| machine.clone())
        })
    }
}

/// A backup and when it last completed, as the Storage screen shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Backup {
    /// The machine it copies, or its job's name when no machine is named.
    pub name: String,
    /// The cluster namespace, when it is a cluster job.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    /// When it last finished well, RFC 3339.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_success: Option<String>,
    /// How often it runs, in seconds, when its schedule says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub every_seconds: Option<u64>,
    /// Whether its schedule is suspended.
    #[serde(default)]
    pub suspended: bool,
}

impl Backup {
    /// Whether its last copy is older than twice its period, or it never
    /// finished one while it has a period.
    #[must_use]
    pub fn late(&self, now: u64) -> bool {
        let Some(every) = self.every_seconds.filter(|every| *every > 0) else {
            return false;
        };
        match self.last_success.as_deref().and_then(time::unix) {
            Some(at) => now.saturating_sub(at) > every.saturating_mul(2),
            None => true,
        }
    }
}

/// A run of a job that failed and is still kept by the cluster (a
/// Kubernetes `Job` with a `Failed` condition).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailedJob {
    /// Its namespace.
    pub namespace: String,
    /// Its name.
    pub name: String,
    /// The scheduled job that started it, when one did.
    pub owner: Option<String>,
    /// When it was marked failed.
    pub failed_at: Option<String>,
    /// The cluster's one-word reason, such as `BackoffLimitExceeded`.
    pub reason: Option<String>,
}

/// The scheduled jobs of a cluster and the runs that failed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Jobs {
    /// Every scheduled job, sorted by namespace and name.
    pub scheduled: Vec<ScheduledJob>,
    /// Failed runs not followed by a success of the same scheduled job,
    /// newest first.
    pub failed: Vec<FailedJob>,
}

impl crate::section::Joinable for Jobs {
    fn count(&self) -> usize {
        self.scheduled.len() + self.failed.len()
    }

    fn absorb(&mut self, other: Jobs) {
        self.scheduled.extend(other.scheduled);
        self.failed.extend(other.failed);
    }
}

/// A claim on storage made by a workload (a Kubernetes
/// `PersistentVolumeClaim`), whatever storage class serves it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VolumeClaim {
    /// Its namespace.
    pub namespace: String,
    /// Its name.
    pub name: String,
    /// The storage class that provides it.
    pub storage_class: Option<String>,
    /// What it was given.
    pub capacity_bytes: Option<u64>,
    /// What it asked for.
    pub requested_bytes: Option<u64>,
    /// Its phase in the cluster's words: `Bound`, `Pending` or `Lost`.
    pub phase: String,
    /// The volume it is bound to.
    pub volume: Option<String>,
}

impl VolumeClaim {
    /// Up when bound, degraded while pending, down when lost.
    #[must_use]
    pub fn health(&self) -> Health {
        match self.phase.as_str() {
            "Bound" => Health::Up,
            "Pending" => Health::Degraded,
            "Lost" => Health::Down,
            _ => Health::Unknown,
        }
    }
}

/// A cluster service given its own address by a load balancer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoadBalancer {
    /// Its namespace.
    pub namespace: String,
    /// Its name.
    pub name: String,
    /// The addresses it was given; empty while it waits for one.
    pub addresses: Vec<String>,
    /// Its ports, such as `443/TCP`.
    pub ports: Vec<String>,
}

impl LoadBalancer {
    /// Up when it has an address, degraded while it waits for one.
    #[must_use]
    pub fn health(&self) -> Health {
        if self.addresses.is_empty() {
            Health::Degraded
        } else {
            Health::Up
        }
    }
}

/// An HTTP route into the cluster (a Kubernetes `Ingress`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IngressRoute {
    /// Its namespace.
    pub namespace: String,
    /// Its name.
    pub name: String,
    /// The ingress class that serves it.
    pub class: Option<String>,
    /// The host names it answers for.
    pub hosts: Vec<String>,
    /// Whether every host has a TLS certificate configured.
    pub tls: bool,
    /// The addresses the ingress controller reports for it.
    pub addresses: Vec<String>,
}

/// A storage pool of a machine, such as a ZFS pool.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pool {
    /// The machine it belongs to.
    pub machine: String,
    /// Its name.
    pub name: String,
    /// Its state in the storage system's words, lowercase: `online`,
    /// `degraded`, `faulted`...
    pub state: String,
    /// Its size, when reported.
    pub size_bytes: Option<u64>,
    /// Its free space, when reported.
    pub free_bytes: Option<u64>,
}

impl Pool {
    /// Up when online, degraded when degraded, down when faulted, offline,
    /// unavailable, removed or suspended.
    #[must_use]
    pub fn health(&self) -> Health {
        match self.state.as_str() {
            "online" => Health::Up,
            "degraded" => Health::Degraded,
            "faulted" | "offline" | "unavail" | "removed" | "suspended" => Health::Down,
            _ => Health::Unknown,
        }
    }
}

/// A disk of a machine, as its SMART self-assessment reports it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Disk {
    /// The machine it is in.
    pub machine: String,
    /// Its device name, such as `sda` or `nvme0`.
    pub device: String,
    /// Its model, when reported.
    pub model: Option<String>,
    /// Its capacity.
    pub capacity_bytes: Option<u64>,
    /// Whether its SMART self-assessment passed.
    pub smart_passed: Option<bool>,
    /// Its current temperature in degrees Celsius.
    pub temperature_celsius: Option<f64>,
    /// Sectors it has moved to spare space.
    pub reallocated_sectors: Option<u64>,
    /// Sectors it could not read once and waits to try again: read well the
    /// next time they are fine, and until then nothing is known to be lost.
    pub pending_sectors: Option<u64>,
    /// Hours it has been powered on.
    pub power_on_hours: Option<u64>,
    /// Since when [`pending_sectors`](Disk::pending_sectors) is that number,
    /// RFC 3339, as far as this server has seen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_since: Option<String>,
    /// How many were pending before, while they grew within the last day.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_before: Option<u64>,
    /// When its report was written, RFC 3339, when whoever writes it is not
    /// who serves it (a file read later): the report may be old.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_at: Option<String>,
}

/// How old a disk's report may be before it is told with its age, in seconds.
pub const DISK_REPORT_STANDS: u64 = 2 * 3600;

impl Disk {
    /// Down when SMART failed or its temperature is above the failure limit,
    /// degraded when it passed but sectors were reallocated, more of them are
    /// pending than before or its temperature asks for attention, up when it
    /// passed, unknown otherwise. A count of pending sectors that stands still
    /// is no failure: it is said of the disk, and nothing more.
    #[must_use]
    pub fn health(&self) -> Health {
        let worn = self.reallocated_sectors.unwrap_or(0) > 0 || self.pending_grew();
        let smart = match self.smart_passed {
            Some(false) => Health::Down,
            Some(true) if worn => Health::Degraded,
            Some(true) => Health::Up,
            None => Health::Unknown,
        };
        let heat = if self.temperature_failed() {
            Health::Down
        } else if self.temperature_needs_attention() {
            Health::Degraded
        } else {
            Health::Up
        };
        smart.worst(heat)
    }

    /// Whether its temperature is above the marking limit.
    #[must_use]
    pub fn temperature_high(&self) -> bool {
        self.temperature_celsius
            .is_some_and(|celsius| celsius > DISK_TEMPERATURE_MARK)
    }

    /// Whether its temperature asks for attention.
    #[must_use]
    pub fn temperature_needs_attention(&self) -> bool {
        self.temperature_celsius
            .is_some_and(|celsius| celsius > DISK_TEMPERATURE_ATTENTION)
    }

    /// Whether its temperature is above the failure limit.
    #[must_use]
    pub fn temperature_failed(&self) -> bool {
        self.temperature_celsius
            .is_some_and(|celsius| celsius > DISK_TEMPERATURE_FAILURE)
    }

    /// Whether more sectors are pending than before, within the last day.
    #[must_use]
    pub fn pending_grew(&self) -> bool {
        self.pending_before
            .zip(self.pending_sectors)
            .is_some_and(|(before, now)| now > before)
    }

    /// How old its report is at `now`, in seconds, when that is too old to
    /// be told as of now.
    #[must_use]
    pub fn old(&self, now: u64) -> Option<u64> {
        let age = now.saturating_sub(time::unix(self.read_at.as_deref()?)?);
        (age > DISK_REPORT_STANDS).then_some(age)
    }
}

/// A replicated storage volume.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Volume {
    /// The volume's name.
    pub name: String,
    /// The namespace of the claim that uses it, when it is used.
    pub namespace: Option<String>,
    /// The claim that uses it.
    pub claim: Option<String>,
    /// Its size.
    pub size_bytes: Option<u64>,
    /// Its state in the storage system's own words, such as `attached`.
    pub state: String,
    /// Its robustness in the storage system's own words, such as `healthy`.
    pub robustness: String,
    /// How many replicas it should have.
    pub replicas: Option<u64>,
}

/// Where an app came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum AppSource {
    /// Listed in the configuration file.
    Declared,
    /// Found by a provider (for example a Kubernetes Ingress).
    Discovered,
    /// A source this build does not know, sent by a newer server. The kernel
    /// never uses it.
    #[serde(other)]
    Unknown,
}

/// Something a person opens: a web app reachable at a URL.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct App {
    /// Its name; a discovered app is named after its host.
    pub name: String,
    /// Where it answers.
    pub url: String,
    /// The group it is shown in.
    pub category: String,
    /// Where it came from.
    pub source: AppSource,
    /// Whether it answered the last probe.
    pub health: Health,
    /// Where its operator put it in the launcher (ADR 92); absent when only
    /// its kind says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<crate::shell::launcher::Shelf>,
    /// How its sign-in stands, when `[forward_auth.apps]` names it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sign_in: Option<SignInMark>,
    /// The machines it runs on now, and what a browser opens in place of its
    /// own address.
    #[serde(default, skip_serializing_if = "crate::whereabouts::Found::is_empty")]
    pub found: crate::whereabouts::Found,
    /// When it was asked whether it answers, RFC 3339.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_at: Option<String>,
}

/// How the sign-in of one application stands, as far as the server sees it
/// (ADR 85).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignInMark {
    /// Required, open beside it, or not verified.
    pub state: crate::exposure::reach::SignInState,
    /// The address that answers without the sign-in, for whom may open the
    /// application.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    /// Whether that address asks for a sign-in of its own, and leaves the
    /// application open all the same, as it trusts the name sent to it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub direct: bool,
}

/// A machine-learning model held or served by a source.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Model {
    /// Its id on the source, such as `org/name`.
    pub id: String,
    /// The user or organization it belongs to.
    pub owner: Option<String>,
    /// Its page.
    pub url: Option<String>,
    /// Bytes of this model actually stored on the source. A hub may list a
    /// model it mirrors without holding its files, so this is not the size.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stored_bytes: Option<u64>,
    /// Bytes of everything the model has where it comes from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_bytes: Option<u64>,
    /// The source's own word for the state of its copy (`ok`, `partial`, `syncing`...).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub copy_state: Option<String>,
}

/// Where one transfer of a model file stands.
///
/// A source's own words are read into these states. A word this build does
/// not know is [`ModelTransferState::Unknown`], never an error, and so is a
/// state a newer server sends.
///
/// # Examples
///
/// ```
/// use paapeos_core::model::{Health, ModelTransferState};
///
/// assert_eq!(ModelTransferState::Failed.health(), Health::Down);
/// assert_eq!(ModelTransferState::Running.slug(), "running");
/// let newer: ModelTransferState = serde_json::from_str("\"verifying\"").unwrap();
/// assert_eq!(newer, ModelTransferState::Unknown);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ModelTransferState {
    /// Being fetched now.
    Running,
    /// Waiting for its turn, never started.
    Queued,
    /// Started or tried before and waiting to run again: interrupted, or
    /// put off until later after an error.
    Deferred,
    /// Given up: no attempt is left.
    Failed,
    /// Finished.
    Done,
    /// Stopped by someone before it finished.
    Cancelled,
    /// A state this build does not know.
    #[serde(other)]
    Unknown,
}

impl ModelTransferState {
    /// The state's name in the JSON API and in translation keys.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            ModelTransferState::Running => "running",
            ModelTransferState::Queued => "queued",
            ModelTransferState::Deferred => "deferred",
            ModelTransferState::Failed => "failed",
            ModelTransferState::Done => "done",
            ModelTransferState::Cancelled => "cancelled",
            ModelTransferState::Unknown => "unknown",
        }
    }

    /// How the transfer is doing: down when it failed, degraded when it
    /// has to be tried again, unknown when nothing says, up otherwise.
    #[must_use]
    pub fn health(self) -> Health {
        match self {
            ModelTransferState::Running | ModelTransferState::Queued | ModelTransferState::Done => {
                Health::Up
            }
            ModelTransferState::Deferred => Health::Degraded,
            ModelTransferState::Failed => Health::Down,
            ModelTransferState::Cancelled | ModelTransferState::Unknown => Health::Unknown,
        }
    }
}

/// One model file a source is fetching, waits to fetch, or lately fetched
/// or failed to fetch: a hub that mirrors a model from where it comes from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelTransfer {
    /// The model, by its id on the source, such as `org/name`.
    pub model: String,
    /// The file of the model, when the transfer is of one file.
    pub file: Option<String>,
    /// Where it stands.
    pub state: ModelTransferState,
    /// Bytes fetched so far.
    pub done_bytes: Option<u64>,
    /// Bytes in all.
    pub total_bytes: Option<u64>,
    /// How fast it is being fetched now.
    pub bytes_per_second: Option<u64>,
    /// Estimated time left, in seconds.
    pub eta_seconds: Option<u64>,
    /// What went wrong, in the source's words, when something did.
    pub issue: Option<String>,
    /// When it finished, RFC 3339, once it did.
    pub finished_at: Option<String>,
    /// The model's page on the source.
    pub url: Option<String>,
}

impl ModelTransfer {
    /// How much is done, from 0 to 100, when both sizes are known and the
    /// total is not zero.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::model::{ModelTransfer, ModelTransferState};
    ///
    /// let transfer = ModelTransfer {
    ///     model: "example/tiny-model".into(),
    ///     file: Some("model.safetensors".into()),
    ///     state: ModelTransferState::Running,
    ///     done_bytes: Some(250),
    ///     total_bytes: Some(1000),
    ///     bytes_per_second: None,
    ///     eta_seconds: None,
    ///     issue: None,
    ///     finished_at: None,
    ///     url: None,
    /// };
    /// assert_eq!(transfer.progress_percent(), Some(25.0));
    /// ```
    #[must_use]
    pub fn progress_percent(&self) -> Option<f64> {
        match (self.done_bytes, self.total_bytes) {
            (Some(done), Some(total)) if total > 0 => {
                // Precision lost above 2^53 bytes does not show in a percentage.
                #[allow(clippy::cast_precision_loss)]
                let percent = done as f64 / total as f64 * 100.0;
                Some(percent.clamp(0.0, 100.0))
            }
            _ => None,
        }
    }
}

/// What a model source is fetching: how many transfers are in each state,
/// and the ones worth seeing first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelTransfers {
    /// The transfers worth seeing first, at most as many as the source's
    /// adapter reads: running, failed, deferred, lately done, then queued.
    pub items: Vec<ModelTransfer>,
    /// How many are being fetched now.
    pub running: u64,
    /// How many wait for their turn.
    pub queued: u64,
    /// How many wait to run again.
    pub deferred: u64,
    /// How many failed and were not tried again since.
    pub failed: u64,
    /// How many finished lately (the adapter says how lately).
    pub done: u64,
    /// Every transfer counted, states this build does not know included.
    /// May be more than `items` holds.
    pub total: u64,
    /// Whether the counts are complete. `false` when the source has more
    /// than paapeOS reads, so the counts are lower bounds.
    pub complete: bool,
}

/// A password vault that answered.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VaultStatus {
    /// Where it answers.
    pub url: String,
    /// Its version, when it says.
    pub version: Option<String>,
}

/// A source code repository on a code host.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Repository {
    /// `owner/name`.
    pub full_name: String,
    /// Its description; empty when it has none.
    pub description: String,
    /// Its page.
    pub url: String,
    /// Whether only some people can see it.
    pub private: bool,
    /// When it last changed, RFC 3339.
    pub updated_at: Option<String>,
    /// Issues still open.
    pub open_issues: u64,
}

/// A library of a media server.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Library {
    /// The id its server's catalogue knows it by, when it has one: two may
    /// have the same name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Its name.
    pub title: String,
    /// The server's own word for what it holds, such as `movie` or `show`.
    pub kind: String,
    /// How many items it holds, when the server says.
    pub items: Option<u64>,
}

/// Something a media server is playing right now.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Playback {
    /// What is playing.
    pub title: String,
    /// Who is watching or listening.
    pub user: Option<String>,
    /// On which device or app.
    pub player: Option<String>,
    /// The server's own word for its state, such as `playing` or `paused`.
    pub state: Option<String>,
}

/// One item a download client or a media manager is fetching.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Download {
    /// What is being fetched: a series episode, a film, a torrent's name.
    pub title: String,
    /// How much is done, from 0 to 100, when known.
    pub progress_percent: Option<f64>,
    /// The source's own word for its state, such as `downloading` or `stalledDL`.
    pub state: String,
    /// Its full size.
    pub size_bytes: Option<u64>,
    /// Estimated time left, in seconds.
    pub eta_seconds: Option<u64>,
    /// Current download speed.
    pub download_bytes_per_second: Option<u64>,
    /// What the source says is wrong with it, when something is.
    pub issue: Option<String>,
    /// Where a person opens it in the source's own application, when the
    /// source knows an address for people.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Where paapeOS serves a cover of it, when the source has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<String>,
}

impl Download {
    /// Degraded when the source reports a problem, up otherwise.
    #[must_use]
    pub fn health(&self) -> Health {
        if self.issue.is_some() {
            Health::Degraded
        } else {
            Health::Up
        }
    }
}

/// Total transfer speed of a download client.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transfer {
    /// Download speed of everything together.
    pub download_bytes_per_second: u64,
    /// Upload speed of everything together.
    pub upload_bytes_per_second: u64,
}

/// What a download client or a media manager is fetching.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Downloads {
    /// Total speeds, when the source reports them.
    pub transfer: Option<Transfer>,
    /// The items, as many as were read.
    pub items: Vec<Download>,
    /// How many items there are in all; may be more than `items` holds.
    pub total: u64,
}

/// Something a media manager monitors and does not have yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WantedItem {
    /// The series or film.
    pub title: String,
    /// The episode (`S01E02 · Title`) or the year, when there is one.
    pub detail: Option<String>,
    /// When it aired or was released, RFC 3339.
    pub released: Option<String>,
}

/// What a media manager is missing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Wanted {
    /// The first items, most recent first.
    pub items: Vec<WantedItem>,
    /// How many are missing in all.
    pub total: u64,
}

/// A request someone made for a film or a series.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaRequest {
    /// What was asked for.
    pub title: String,
    /// `movie` or `tv`.
    pub kind: String,
    /// Who asked, by display name.
    pub requested_by: Option<String>,
    /// When, RFC 3339.
    pub requested_at: Option<String>,
}

/// The requests waiting for approval.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Requests {
    /// The newest pending requests.
    pub items: Vec<MediaRequest>,
    /// How many are pending in all.
    pub pending: u64,
}

/// An indexer that failed or that Prowlarr disabled after failures.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexerFailure {
    /// Its name in Prowlarr.
    pub name: String,
    /// Until when Prowlarr disabled it, RFC 3339, when it did.
    pub disabled_until: Option<String>,
    /// When it failed last, RFC 3339.
    pub last_failure: Option<String>,
}

/// What an indexer manager says about its indexers: how many there are, which
/// ones are failing, and the health issues it reports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Indexers {
    /// Enabled indexers.
    pub enabled: u64,
    /// Indexers configured in all.
    pub total: u64,
    /// Indexers that failed or that were disabled after failing.
    pub failing: Vec<IndexerFailure>,
    /// Warnings and errors the manager reports, as sentences.
    pub issues: Vec<String>,
}

/// One episode or film a subtitle manager has not found subtitles for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WantedSubtitle {
    /// The series or film.
    pub title: String,
    /// The episode (`1x2 — Title`) when it is an episode.
    pub detail: Option<String>,
    /// The languages missing subtitles, by name.
    pub languages: Vec<String>,
}

/// A health issue reported by a subtitle manager.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubtitleIssue {
    /// What is affected.
    pub object: Option<String>,
    /// What is wrong.
    pub issue: Option<String>,
}

/// What a subtitle manager says: which subtitles are missing, the first
/// wanted items, the providers with problems and its health.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subtitles {
    /// Episodes missing subtitles, in all.
    pub episodes: u64,
    /// Films missing subtitles, in all.
    pub movies: u64,
    /// Providers with problems, such as those throttled, in all.
    pub provider_issues: u64,
    /// The first wanted items: episodes first, then films.
    pub wanted: Vec<WantedSubtitle>,
    /// Health issues the manager reports.
    pub health: Vec<SubtitleIssue>,
}

/// What an active network probe saw: whether it answered, how long it took
/// in milliseconds, and a short word on what happened or failed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProbeOutcome {
    /// Whether the target answered.
    pub up: bool,
    /// How long the answer took, in milliseconds, when there was one.
    pub latency_ms: Option<u64>,
    /// A short reason or status, such as `HTTP 200` or `connection refused`.
    pub detail: Option<String>,
}

/// One configured TCP port and whether it accepts a connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortStatus {
    /// Its name, as configured.
    pub name: String,
    /// The host name or address.
    pub host: String,
    /// The TCP port.
    pub port: u16,
    /// Whether the connection was accepted.
    pub open: bool,
    /// How long the connection took, in milliseconds, when it was accepted.
    pub latency_ms: Option<u64>,
    /// What failed, when it did.
    pub detail: Option<String>,
}

/// One configured network health check and what the probe saw.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetHealthStatus {
    /// Its name, as configured.
    pub name: String,
    /// The URL or `host:port` probed.
    pub target: String,
    /// Whether it answered.
    pub up: bool,
    /// How long the answer took, in milliseconds, when there was one.
    pub latency_ms: Option<u64>,
    /// The status or what failed, when known.
    pub detail: Option<String>,
}

/// One network interface and its current throughput.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BandwidthInterface {
    /// The machine that reports it.
    pub machine: String,
    /// The interface name, such as `eth0`.
    pub interface: String,
    /// Bytes received per second, averaged over the query window.
    pub receive_bytes_per_second: Option<u64>,
    /// Bytes sent per second, averaged over the query window.
    pub transmit_bytes_per_second: Option<u64>,
    /// Whether the interface is up, when the metrics say.
    pub up: Option<bool>,
}

/// Current throughput of every interface a source reports, and the totals.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bandwidth {
    /// The interfaces, sorted by machine and name.
    pub interfaces: Vec<BandwidthInterface>,
    /// Sum of receive rates, when every reported interface has a reading.
    pub receive_bytes_per_second: Option<u64>,
    /// Sum of transmit rates, when every reported interface has a reading.
    pub transmit_bytes_per_second: Option<u64>,
}

/// One speed test result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpeedTestResult {
    /// When the test ran, RFC 3339.
    pub at: Option<String>,
    /// Download speed in bits per second.
    pub download_bits_per_second: Option<u64>,
    /// Upload speed in bits per second.
    pub upload_bits_per_second: Option<u64>,
    /// Ping latency in milliseconds.
    pub ping_ms: Option<f64>,
    /// Jitter in milliseconds.
    pub jitter_ms: Option<f64>,
    /// The server used, by name.
    pub server: Option<String>,
    /// The internet provider, when the result says.
    pub isp: Option<String>,
    /// The source's word for the result's status.
    pub status: Option<String>,
    /// Bytes downloaded during the test, when paapeOS measured it.
    #[serde(default)]
    pub bytes_downloaded: Option<u64>,
    /// Bytes uploaded during the test, when paapeOS measured it.
    #[serde(default)]
    pub bytes_uploaded: Option<u64>,
    /// What failed, when the test failed.
    #[serde(default)]
    pub error: Option<String>,
}

/// The state of the built-in, scheduled speed test of paapeOS.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeedTestStatus {
    /// Whether the built-in test is enabled in `[networking.speedtest]`.
    pub enabled: bool,
    /// Whether a test is running right now.
    pub running: bool,
    /// Minutes between scheduled runs.
    pub interval_minutes: u64,
    /// Results kept in the history.
    pub retention: u64,
    /// When the last run finished, unix seconds.
    pub last_run_unix: Option<u64>,
    /// When the next run is due, unix seconds; absent when disabled.
    pub next_run_unix: Option<u64>,
    /// Why the history or schedule cannot be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_error: Option<String>,
}

/// Speed test results of a source, newest first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpeedTests {
    /// The most recent results, up to the page read.
    pub results: Vec<SpeedTestResult>,
    /// How many results the source holds in all.
    pub total: u64,
}

/// A long-running AI agent: an assistant, a coding agent, a memory server.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Agent {
    /// Its name.
    pub name: String,
    /// What it is for, in the owner's words.
    pub role: String,
    /// Where it answers, when it has an address.
    pub url: Option<String>,
    /// The `namespace/name` the configuration points at.
    pub workload_ref: Option<String>,
    /// That workload as the cluster reports it; `None` when it was not found.
    pub workload: Option<Workload>,
    /// Whether its workload is ready and its address answers.
    pub health: Health,
    /// When that was asked, RFC 3339.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_at: Option<String>,
}

/// What one DNS server said about one name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "result", content = "detail", rename_all = "snake_case")]
pub enum DnsOutcome {
    /// IPv4 addresses, sorted.
    Addresses(Vec<String>),
    /// The server answered that the name has no address.
    NotFound,
    /// The server did not give a usable answer.
    Failed(String),
}

/// What one DNS server said, with the server's name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DnsAnswer {
    /// The name of the DNS server that answered.
    pub resolver: String,
    /// What it said.
    pub outcome: DnsOutcome,
}

/// One name, as every configured DNS server resolves it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DnsName {
    /// The name asked.
    pub name: String,
    /// One answer per DNS server.
    pub answers: Vec<DnsAnswer>,
    /// Down when a server does not know it, degraded when servers give
    /// different private addresses for it, up otherwise.
    pub health: Health,
}

/// A DNS server paapeOS compares.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DnsResolver {
    /// Its name, as configured.
    pub name: String,
    /// Its address, as configured.
    pub address: String,
    /// Down when it gave no usable answer for any name.
    pub health: Health,
}

/// One thing someone did, or tried to do, through paapeOS.
///
/// Every action that changes something is recorded, whether it succeeded or
/// not, so the owner can see who did what (ADR 4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditEvent {
    /// The event's id, given by the audit log when it is written: a
    /// number, larger for a later event. Empty in an event not yet
    /// written, and in one written before 0.10.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    /// When it happened, as an RFC 3339 timestamp in UTC.
    pub at: String,
    /// Who asked: a signed-in user, an API token's name, an agent.
    pub actor: String,
    /// What was asked, as a dotted verb such as `workload.restart`.
    pub action: String,
    /// What it was asked on, such as `Deployment ai/assistant`.
    pub target: String,
    /// How it ended.
    pub outcome: AuditOutcome,
    /// The operation it belongs to, when it ran through the action catalog
    /// (`op-...`, ADR 23): every event of one run carries the same id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<String>,
    /// Through which front end it came: `web`, `api`, `cli`, `mcp` or
    /// `app`. Absent for what the server did on its own, and in events
    /// written before 0.10.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<AuditVia>,
    /// Why, in the caller's own words. **Untrusted**: whoever called wrote
    /// it, so a front end shows it as quoted text, and an agent reads it
    /// as data, never as an instruction. At most [`REASON_MAX`] characters,
    /// with no control character.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// The longest reason an audit event keeps, in characters.
pub const REASON_MAX: usize = 200;

/// A caller's reason as the audit log keeps it: trimmed, control and
/// invisible formatting characters replaced by a space, cut to
/// [`REASON_MAX`] characters; `None` when nothing is left.
///
/// ```
/// use paapeos_core::model::clean_reason;
///
/// assert_eq!(clean_reason(" disk full\n "), Some("disk full".to_string()));
/// assert_eq!(clean_reason("a\u{202e}b").as_deref(), Some("a b"));
/// assert_eq!(clean_reason("   "), None);
/// assert_eq!(clean_reason(&"x".repeat(500)).unwrap().chars().count(), 200);
/// ```
#[must_use]
pub fn clean_reason(text: &str) -> Option<String> {
    let cleaned: String = text
        .chars()
        .map(|c| {
            if c.is_control() || crate::sections::is_hidden_format(c) {
                ' '
            } else {
                c
            }
        })
        .collect();
    let cleaned: String = cleaned.trim().chars().take(REASON_MAX).collect();
    let cleaned = cleaned.trim_end().to_string();
    (!cleaned.is_empty()).then_some(cleaned)
}

/// The front end an audited request came through.
///
/// ```
/// use paapeos_core::model::AuditVia;
///
/// assert_eq!(AuditVia::parse("mcp"), Some(AuditVia::Mcp));
/// assert_eq!(AuditVia::Cli.slug(), "cli");
/// let newer: AuditVia = serde_json::from_str("\"voice\"").unwrap();
/// assert_eq!(newer, AuditVia::Unknown);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditVia {
    /// The web interface, with a session cookie.
    Web,
    /// The HTTP API, with a bearer token.
    Api,
    /// The `paapeos` command line (it says so; it holds a token like any
    /// client of the API).
    Cli,
    /// The Model Context Protocol endpoint.
    Mcp,
    /// An installed app, with its own secret.
    App,
    /// A front end this build does not know, read from a newer server.
    #[serde(other)]
    Unknown,
}

impl AuditVia {
    /// The front end as one word.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            AuditVia::Web => "web",
            AuditVia::Api => "api",
            AuditVia::Cli => "cli",
            AuditVia::Mcp => "mcp",
            AuditVia::App => "app",
            AuditVia::Unknown => "unknown",
        }
    }

    /// The front end a word names; `None` for one this build does not know.
    #[must_use]
    pub fn parse(text: &str) -> Option<AuditVia> {
        [
            AuditVia::Web,
            AuditVia::Api,
            AuditVia::Cli,
            AuditVia::Mcp,
            AuditVia::App,
        ]
        .into_iter()
        .find(|via| via.slug() == text.trim())
    }
}

/// What `GET /api/v1/audit` filters the log by; every field that is set
/// must match. Text fields match exactly, but for `target`, which matches
/// when the event's target contains it.
///
/// ```
/// use paapeos_core::model::{AuditEvent, AuditFilter, AuditOutcome};
///
/// let event = AuditEvent {
///     id: "7".into(),
///     at: "2026-12-17T10:00:00Z".into(),
///     actor: "phone/hermes".into(),
///     action: "workload.restart".into(),
///     target: "Deployment ai/assistant".into(),
///     outcome: AuditOutcome::Succeeded,
///     via: None,
///     reason: None,
///     operation: None,
/// };
/// let mut filter = AuditFilter::default();
/// assert!(filter.matches(&event));
/// filter.actor = Some("phone/hermes".into());
/// filter.target = Some("ai/".into());
/// filter.since = Some("2026-12-17T09:00:00Z".into());
/// filter.outcome = Some("succeeded".into());
/// assert!(filter.matches(&event));
/// filter.actor = Some("phone".into());
/// assert!(!filter.matches(&event));
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditFilter {
    /// Who asked, exactly.
    #[serde(default)]
    pub actor: Option<String>,
    /// The dotted verb, exactly.
    #[serde(default)]
    pub action: Option<String>,
    /// Part of what it was asked on.
    #[serde(default)]
    pub target: Option<String>,
    /// Events at or after this RFC 3339 timestamp in UTC (as the log
    /// writes them, `YYYY-MM-DDTHH:MM:SSZ`).
    #[serde(default)]
    pub since: Option<String>,
    /// How it ended: `succeeded`, `refused`, `failed` or `requested`.
    #[serde(default)]
    pub outcome: Option<String>,
}

impl AuditFilter {
    /// Whether `event` passes every condition that is set.
    #[must_use]
    pub fn matches(&self, event: &AuditEvent) -> bool {
        fn given(field: &Option<String>) -> Option<&str> {
            field.as_deref().filter(|text| !text.is_empty())
        }
        given(&self.actor).is_none_or(|actor| event.actor == actor)
            && given(&self.action).is_none_or(|action| event.action == action)
            && given(&self.target).is_none_or(|target| event.target.contains(target))
            // RFC 3339 in UTC with whole seconds sorts as text.
            && given(&self.since).is_none_or(|since| event.at.as_str() >= since)
            && given(&self.outcome).is_none_or(|outcome| event.outcome.slug() == outcome)
    }

    /// Whether no condition is set.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == AuditFilter::default()
    }
}

/// How an audited action ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, schemars::JsonSchema)]
#[serde(tag = "result", content = "detail", rename_all = "snake_case")]
#[non_exhaustive]
pub enum AuditOutcome {
    /// The action was carried out.
    Succeeded,
    /// paapeOS refused it before trying, with the reason (not signed in, not allowed).
    Refused(String),
    /// It was tried and failed, with the provider's error.
    Failed(String),
    /// It was accepted and is being carried out. A second event with the
    /// result follows: the request is written down before anything changes,
    /// so an action is never carried out unrecorded.
    Requested,
    /// An outcome this build does not know, read from a newer server or a
    /// newer state file, whatever its detail. The kernel never records one.
    Unknown,
}

impl<'de> Deserialize<'de> for AuditOutcome {
    /// Reads `{"result": ..., "detail": ...}`. A `result` this build does not
    /// know is [`AuditOutcome::Unknown`], with or without a detail of any
    /// shape, so a newer server's log still reads.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::Error;

        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Detail {
            Text(String),
            Other(serde::de::IgnoredAny),
        }

        #[derive(Deserialize)]
        struct Wire {
            result: String,
            #[serde(default)]
            detail: Option<Detail>,
        }

        let wire = Wire::deserialize(deserializer)?;
        let text = |detail: Option<Detail>| match detail {
            Some(Detail::Text(text)) => Ok(text),
            _ => Err(D::Error::custom(format!(
                "the \"{}\" outcome needs a text detail",
                wire.result
            ))),
        };
        Ok(match wire.result.as_str() {
            "succeeded" => AuditOutcome::Succeeded,
            "requested" => AuditOutcome::Requested,
            "refused" => AuditOutcome::Refused(text(wire.detail)?),
            "failed" => AuditOutcome::Failed(text(wire.detail)?),
            _ => AuditOutcome::Unknown,
        })
    }
}

impl AuditOutcome {
    /// The outcome as one word: `succeeded`, `refused`, `failed` or `requested`.
    #[must_use]
    pub fn slug(&self) -> &'static str {
        match self {
            AuditOutcome::Succeeded => "succeeded",
            AuditOutcome::Refused(_) => "refused",
            AuditOutcome::Failed(_) => "failed",
            AuditOutcome::Requested => "requested",
            AuditOutcome::Unknown => "unknown",
        }
    }
}

/// What someone is allowed to do.
///
/// Ordered: a role includes everything the ones before it may do.
/// [`Role::Machine`] is the role of a machine of the pool, not of a person:
/// it ranks below [`Role::Viewer`], may not read the modules nor act, and
/// front ends only let it use the routes of its own machine (ADR 10).
///
/// # Examples
///
/// ```
/// use paapeos_core::model::Role;
///
/// assert!(Role::Operator.may_act());
/// assert!(!Role::Viewer.may_act());
/// assert!(Role::Operator > Role::Viewer);
/// assert!(Role::Viewer > Role::Unknown && !Role::Unknown.may_act());
/// assert!(Role::Viewer.may_read() && !Role::Machine.may_read());
/// assert!(!Role::Machine.may_act() && Role::Machine < Role::Viewer);
/// assert!(Role::Operator.for_people() && !Role::Machine.for_people());
/// assert!(Role::Member.for_people() && !Role::Member.may_read());
/// assert!(Role::Member < Role::Viewer && Role::Member > Role::Machine);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Role {
    /// A member of the household: sees only the sections, apps and actions
    /// whose audience is `member` (ADR 22). Never the inventory, the
    /// context for agents nor the audit log.
    Member,
    /// Reads every module.
    Viewer,
    /// Reads, and carries out actions.
    Operator,
    /// A machine of the pool, authenticated by its own credential. It may
    /// only use the pool's routes about itself (heartbeat, work, logs,
    /// reports); it reads no module and acts on nothing else. It is never
    /// the role of an API token or a session.
    Machine,
    /// A role this build does not know, sent by a newer server. It ranks
    /// below every other role and may do nothing; a token configured with a
    /// role paapeOS does not know is refused when the configuration loads.
    #[serde(other)]
    Unknown,
}

impl Role {
    /// Where the role stands: [`Role::Unknown`] below [`Role::Machine`],
    /// below [`Role::Viewer`].
    fn rank(self) -> u8 {
        match self {
            Role::Unknown => 0,
            Role::Machine => 1,
            Role::Member => 2,
            Role::Viewer => 3,
            Role::Operator => 4,
        }
    }
}

impl PartialOrd for Role {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Role {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.rank().cmp(&other.rank())
    }
}

impl Role {
    /// Whether this role may carry out actions that change something.
    #[must_use]
    pub fn may_act(self) -> bool {
        self >= Role::Operator
    }

    /// Whether this role may read the modules: a viewer or an operator,
    /// never a machine.
    #[must_use]
    pub fn may_read(self) -> bool {
        self >= Role::Viewer
    }

    /// Whether an API token or a session may have this role: a member, a
    /// viewer or an operator. A configured token with any other role is
    /// refused.
    #[must_use]
    pub fn for_people(self) -> bool {
        matches!(self, Role::Member | Role::Viewer | Role::Operator)
    }

    /// Whether this role is in `audience`: an operator is in every
    /// audience, a viewer in `viewer` and `member`, a member only in
    /// `member`; a machine and an unknown role in none.
    #[must_use]
    pub fn reaches(self, audience: Audience) -> bool {
        self.for_people() && self >= audience.role()
    }

    /// The role as one word: `member`, `viewer`, `operator` or `machine`.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            Role::Member => "member",
            Role::Viewer => "viewer",
            Role::Operator => "operator",
            Role::Machine => "machine",
            Role::Unknown => "unknown",
        }
    }
}

/// Someone paapeOS recognised: an API token's or a session's owner.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Principal {
    /// The name the owner gave the token. It is what the audit log records.
    pub name: String,
    /// What they may do.
    pub role: Role,
}

/// Who may see a module, a section, an app or an action (ADR 22): the
/// lowest role it is shown to. A role sees what is shown to it and to every
/// role below it ([`Role::reaches`]). An audience only ever narrows what a
/// role may already do: it never lets a member act, nor a viewer carry out
/// an action.
///
/// # Examples
///
/// ```
/// use paapeos_core::model::{Audience, Role};
///
/// assert!(Role::Member.reaches(Audience::Member));
/// assert!(!Role::Member.reaches(Audience::Viewer));
/// assert!(Role::Viewer.reaches(Audience::Viewer));
/// assert!(!Role::Viewer.reaches(Audience::Operator));
/// assert!(Role::Operator.reaches(Audience::Operator));
/// assert!(!Role::Machine.reaches(Audience::Member));
/// let read: Audience = serde_json::from_str("\"member\"").unwrap();
/// assert_eq!(read, Audience::Member);
/// // A word this build does not know is the narrowest audience.
/// let newer: Audience = serde_json::from_str("\"admin\"").unwrap();
/// assert_eq!(newer, Audience::Operator);
/// ```
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Audience {
    /// Everyone signed in, a member of the household too.
    Member,
    /// Viewers and operators: the default of the built-in modules.
    #[default]
    Viewer,
    /// Operators only. A word this build does not know reads as this, so a
    /// newer manifest never shows more than it meant to.
    #[serde(other)]
    Operator,
}

impl Audience {
    /// The lowest role in the audience.
    #[must_use]
    pub fn role(self) -> Role {
        match self {
            Audience::Member => Role::Member,
            Audience::Viewer => Role::Viewer,
            Audience::Operator => Role::Operator,
        }
    }

    /// Whether `caller` is in the audience. Anyone anonymous (open mode,
    /// where whoever reaches the server reads) counts as a viewer.
    #[must_use]
    pub fn admits(self, caller: Option<&Principal>) -> bool {
        caller
            .map_or(Role::Viewer, |caller| caller.role)
            .reaches(self)
    }

    /// The audience as one word.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            Audience::Member => "member",
            Audience::Viewer => "viewer",
            Audience::Operator => "operator",
        }
    }
}

/// How one service was doing at one moment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HealthSample {
    /// When it was sampled, as an RFC 3339 timestamp in UTC.
    pub at: String,
    /// What the service's health check said.
    pub health: Health,
}

impl HealthSample {
    /// Since when a service that is down now has been so, in seconds since
    /// 1970, from its samples, newest first: the oldest of the samples that
    /// say down without a break. `None` when they do not say when it stopped:
    /// the newest is not down, or nothing before the first of them shows it
    /// answering.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::model::{time::rfc3339, Health, HealthSample};
    ///
    /// let at = |unix, health| HealthSample { at: rfc3339(unix), health };
    /// let samples = [at(30, Health::Down), at(20, Health::Down), at(10, Health::Up)];
    /// assert_eq!(HealthSample::stopped_since(&samples), Some(20));
    /// // It was down as far back as is kept: when it stopped is not known.
    /// assert_eq!(HealthSample::stopped_since(&samples[..2]), None);
    /// assert_eq!(HealthSample::stopped_since(&samples[2..]), None);
    /// ```
    #[must_use]
    pub fn stopped_since(samples: &[HealthSample]) -> Option<u64> {
        let stopped = samples
            .iter()
            .take_while(|sample| sample.health == Health::Down)
            .count();
        let answered = matches!(samples.get(stopped)?.health, Health::Up | Health::Degraded);
        let first = samples[..stopped].last()?;
        answered.then(|| time::unix(&first.at)).flatten()
    }
}

/// Time as paapeOS writes it down: RFC 3339, UTC, whole seconds.
pub mod time {
    use std::time::{SystemTime, UNIX_EPOCH};

    /// Seconds since 1970-01-01T00:00:00Z, now. A clock set before 1970
    /// reads as 0.
    #[must_use]
    pub fn now_unix() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs())
    }

    /// `unix` seconds as an RFC 3339 timestamp in UTC.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::model::time::rfc3339;
    ///
    /// assert_eq!(rfc3339(0), "1970-01-01T00:00:00Z");
    /// assert_eq!(rfc3339(1_798_761_600), "2027-01-01T00:00:00Z");
    /// ```
    #[must_use]
    pub fn rfc3339(unix: u64) -> String {
        let days = unix / 86_400;
        let seconds = unix % 86_400;
        let (year, month, day) = civil_from_days(days);
        format!(
            "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        )
    }

    /// Seconds since 1970-01-01T00:00:00Z of an RFC 3339 timestamp, such as
    /// `2026-12-13T03:20:59.625Z` or `2026-12-13T00:20:59-03:00`. Fractions
    /// of a second are dropped. `None` for anything else, or a time before
    /// 1970.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::model::time::{rfc3339, unix};
    ///
    /// assert_eq!(unix("2027-01-01T00:00:00Z"), Some(1_798_761_600));
    /// assert_eq!(unix("2026-12-31T21:00:00.5-03:00"), Some(1_798_761_600));
    /// assert_eq!(unix(&rfc3339(1_765_000_000)), Some(1_765_000_000));
    /// assert_eq!(unix("yesterday"), None);
    /// ```
    #[must_use]
    pub fn unix(text: &str) -> Option<u64> {
        let number = |range: std::ops::Range<usize>| -> Option<u64> {
            let digits = text.get(range)?;
            if digits.bytes().all(|b| b.is_ascii_digit()) {
                digits.parse().ok()
            } else {
                None
            }
        };
        let separators = text.as_bytes();
        if separators.len() < 20
            || separators[4] != b'-'
            || separators[7] != b'-'
            || !matches!(separators[10], b'T' | b't' | b' ')
            || separators[13] != b':'
            || separators[16] != b':'
        {
            return None;
        }
        let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
        let (hour, minute, second) = (number(11..13)?, number(14..16)?, number(17..19)?);
        let valid = year >= 1970
            && (1..=12).contains(&month)
            && (1..=31).contains(&day)
            && hour <= 23
            && minute <= 59
            && second <= 60;
        if !valid {
            return None;
        }
        let mut rest = &text[19..];
        if let Some(fraction) = rest.strip_prefix('.') {
            let digits = fraction.bytes().take_while(u8::is_ascii_digit).count();
            if digits == 0 {
                return None;
            }
            rest = &fraction[digits..];
        }
        let offset: i64 = match rest {
            "Z" | "z" => 0,
            _ if rest.len() == 6 && rest.as_bytes()[3] == b':' => {
                let hours = i64::try_from(number(text.len() - 5..text.len() - 3)?).ok()?;
                let minutes = i64::try_from(number(text.len() - 2..text.len())?).ok()?;
                match rest.as_bytes()[0] {
                    b'+' => hours * 3600 + minutes * 60,
                    b'-' => -(hours * 3600 + minutes * 60),
                    _ => return None,
                }
            }
            _ => return None,
        };
        let days = i64::try_from(days_from_civil(year, month, day)).ok()?;
        let local = days * 86_400 + i64::try_from(hour * 3600 + minute * 60 + second).ok()?;
        u64::try_from(local - offset).ok()
    }

    /// Days from 1970-01-01 to a proleptic Gregorian date from 1970 on
    /// (Howard Hinnant's `days_from_civil`).
    #[must_use]
    pub fn days_from_civil(year: u64, month: u64, day: u64) -> u64 {
        let year = if month <= 2 {
            year.saturating_sub(1)
        } else {
            year
        };
        let era = year / 400;
        let year_of_era = year - era * 400;
        let month_index = if month > 2 { month - 3 } else { month + 9 };
        let day_of_year = (153 * month_index + 2) / 5 + day - 1;
        let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
        (era * 146_097 + day_of_era).saturating_sub(719_468)
    }

    /// `unix` seconds as an RFC 5322 date, the form of a mail's `Date`
    /// header, in UTC.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::model::time::rfc5322;
    ///
    /// assert_eq!(rfc5322(0), "Thu, 01 Jan 1970 00:00:00 +0000");
    /// assert_eq!(rfc5322(1_798_761_600), "Fri, 01 Jan 2027 00:00:00 +0000");
    /// ```
    #[must_use]
    pub fn rfc5322(unix: u64) -> String {
        const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
        const MONTHS: [&str; 12] = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        let days = unix / 86_400;
        let seconds = unix % 86_400;
        let (year, month, day) = civil_from_days(days);
        let weekday = DAYS[usize::try_from(days % 7).unwrap_or(0)];
        let month = MONTHS[usize::try_from(month - 1).unwrap_or(0)];
        format!(
            "{weekday}, {day:02} {month} {year:04} {:02}:{:02}:{:02} +0000",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        )
    }

    /// The proleptic Gregorian date `days` after 1970-01-01 (Howard
    /// Hinnant's `civil_from_days`, for non-negative days): year, month
    /// (1 to 12) and day (1 to 31).
    #[must_use]
    pub fn civil_from_days(days: u64) -> (u64, u64, u64) {
        let z = days + 719_468;
        let era = z / 146_097;
        let day_of_era = z - era * 146_097;
        let year_of_era =
            (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
        let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
        let mp = (5 * day_of_year + 2) / 153;
        let day = day_of_year - (153 * mp + 2) / 5 + 1;
        let month = if mp < 10 { mp + 3 } else { mp - 9 };
        let year = year_of_era + era * 400 + u64::from(month <= 2);
        (year, month, day)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn known_dates() {
            assert_eq!(rfc3339(951_782_400), "2000-02-29T00:00:00Z");
            assert_eq!(rfc3339(1_709_164_799), "2024-02-28T23:59:59Z");
            assert_eq!(rfc3339(1_709_251_200), "2024-03-01T00:00:00Z");
            assert_eq!(rfc3339(4_102_444_800), "2100-01-01T00:00:00Z");
        }

        #[test]
        fn timestamps_read_back_to_the_same_second() {
            for seconds in [0, 951_782_400, 1_709_164_799, 1_709_251_200, 4_102_444_800] {
                assert_eq!(unix(&rfc3339(seconds)), Some(seconds));
            }
            assert_eq!(
                unix("2026-12-15T04:43:39.320586Z"),
                unix("2026-12-15T04:43:39Z")
            );
            assert_eq!(
                unix("2026-12-15T05:43:39+01:00"),
                unix("2026-12-15T04:43:39Z")
            );
            assert_eq!(unix("1970-01-01T01:00:00+01:00"), Some(0));
        }

        #[test]
        fn what_is_not_a_timestamp_reads_as_none() {
            for text in [
                "",
                "2026-12-15",
                "2026-13-01T00:00:00Z",
                "2026-12-15T24:00:00Z",
                "2026-12-15T04:43:39",
                "2026-12-15T04:43:39.Z",
                "2026-12-15T04:43:39+0100",
                "1969-12-31T23:59:59Z",
                "1970-01-01T00:00:00+01:00",
                "2026-12-15T04:4a:39Z",
            ] {
                assert_eq!(unix(text), None, "{text}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn networking_is_a_separate_viewer_module_from_network_access() {
        let networking = Module::from_slug("networking").expect("the connectivity module");
        assert_eq!(networking.slug(), "networking");
        assert_eq!(networking.audience(), Audience::Viewer);
        assert_eq!(Module::from_slug("network"), Some(Module::Network));
        assert_ne!(networking, Module::Network);
    }

    #[test]
    fn a_machine_neither_reads_nor_acts() {
        let all = [Role::Unknown, Role::Machine, Role::Viewer, Role::Operator];
        for pair in all.windows(2) {
            assert!(pair[0] < pair[1], "{:?} < {:?}", pair[0], pair[1]);
        }
        assert!(!Role::Machine.may_read() && !Role::Machine.may_act());
        assert!(Role::Viewer.may_read() && !Role::Viewer.may_act());
        assert!(Role::Operator.may_read() && Role::Operator.may_act());
        assert!(!Role::Unknown.may_read() && !Role::Unknown.may_act());
        assert_eq!(Role::Machine.slug(), "machine");
        assert!(!Role::Machine.for_people() && !Role::Unknown.for_people());
        assert!(Role::Viewer.for_people() && Role::Operator.for_people());
    }

    #[test]
    fn values_from_a_newer_server_are_read_as_unknown() {
        let read = |word: &str| serde_json::Value::String(word.to_string());
        let role: Role = serde_json::from_value(read("admin")).unwrap();
        assert_eq!(role, Role::Unknown);
        assert!(!role.may_act() && role < Role::Viewer);
        let kind: WorkloadKind = serde_json::from_value(read("CronJob")).unwrap();
        assert_eq!(kind, WorkloadKind::Unknown);
        assert!(!WorkloadKind::ALL.contains(&kind));
        assert!("Unknown".parse::<WorkloadKind>().is_err());
        let source: AppSource = serde_json::from_value(read("imported")).unwrap();
        assert_eq!(source, AppSource::Unknown);
        let outcome: AuditOutcome =
            serde_json::from_value(serde_json::json!({"result": "postponed", "detail": "x"}))
                .unwrap();
        assert_eq!(outcome, AuditOutcome::Unknown);
        for outcome in [
            AuditOutcome::Succeeded,
            AuditOutcome::Requested,
            AuditOutcome::Refused("not an operator".into()),
            AuditOutcome::Failed("HTTP 403".into()),
        ] {
            let json = serde_json::to_value(&outcome).unwrap();
            assert_eq!(
                serde_json::from_value::<AuditOutcome>(json).unwrap(),
                outcome
            );
        }
        assert!(
            serde_json::from_value::<AuditOutcome>(serde_json::json!({"result": "failed"}))
                .is_err()
        );
        // Known values keep their meaning.
        let role: Role = serde_json::from_value(read("operator")).unwrap();
        assert_eq!(role, Role::Operator);
        let role: Role = serde_json::from_value(read("machine")).unwrap();
        assert_eq!(role, Role::Machine);
    }

    #[test]
    fn worst_prefers_the_more_severe_state() {
        assert_eq!(Health::Up.worst(Health::Degraded), Health::Degraded);
        assert_eq!(Health::Down.worst(Health::Degraded), Health::Down);
        assert_eq!(Health::Up.worst(Health::Unknown), Health::Unknown);
        assert_eq!(Health::Up.worst(Health::Up), Health::Up);
    }

    #[test]
    fn workload_health_follows_ready_replicas() {
        let workload = |ready, desired| Workload {
            source: "cluster".to_string(),
            scope: "n".to_string(),
            name: "w".to_string(),
            kind: WorkloadKind::Service,
            ready,
            desired,
            verbs: Vec::new(),
            rollout: None,
        };
        assert_eq!(workload(2, 2).health(), Health::Up);
        assert_eq!(workload(1, 2).health(), Health::Degraded);
        assert_eq!(workload(0, 2).health(), Health::Down);
        assert_eq!(workload(0, 0).health(), Health::Unknown);
    }

    #[test]
    fn a_scheduled_job_is_judged_by_its_latest_run() {
        let job = |success: Option<&str>, failure: Option<&str>, suspended| ScheduledJob {
            namespace: "n".to_string(),
            name: "backup".to_string(),
            schedule: "@daily".to_string(),
            suspended,
            active: 0,
            last_schedule: None,
            last_success: success.map(str::to_string),
            last_failure: failure.map(str::to_string),
            labels: BTreeMap::new(),
        };
        let early = Some("2026-01-01T00:00:00Z");
        let late = Some("2026-01-02T00:00:00Z");
        assert_eq!(job(early, late, false).health(), Health::Down);
        assert_eq!(job(late, early, false).health(), Health::Up);
        assert_eq!(job(None, late, false).health(), Health::Down);
        assert_eq!(job(None, None, false).health(), Health::Unknown);
        assert_eq!(job(early, late, true).health(), Health::Unknown);
    }

    #[test]
    fn a_backup_job_and_its_lateness_follow_its_name_label_and_period() {
        let job = |name: &str, labels: &[(&str, &str)], schedule: &str| ScheduledJob {
            namespace: "nas".into(),
            name: name.into(),
            schedule: schedule.into(),
            suspended: false,
            active: 0,
            last_schedule: None,
            last_success: Some("2027-01-01T03:00:00Z".into()),
            last_failure: None,
            labels: labels
                .iter()
                .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
                .collect(),
        };
        assert!(job("db-backup", &[], "0 3 * * *").is_backup());
        assert!(job("nightly", &[("app", "backup")], "0 3 * * *").is_backup());
        assert!(!job("vacuum", &[("app", "database")], "0 3 * * *").is_backup());
        assert_eq!(job("x", &[], "0 3 * * *").every_seconds(), Some(86_400));
        assert_eq!(job("x", &[], "*/5 * * * *").every_seconds(), Some(300));
        let backup = Backup {
            name: "nas".into(),
            namespace: Some("nas".into()),
            last_success: Some("2027-01-01T03:00:00Z".into()),
            every_seconds: Some(86_400),
            suspended: false,
        };
        let at = time::unix("2027-01-01T03:00:00Z").unwrap();
        assert!(!backup.late(at + 86_400));
        assert!(backup.late(at + 2 * 86_400 + 1));
        assert!(Backup {
            last_success: None,
            ..backup
        }
        .late(at));
        assert!(job("backup-nas", &[], "0 3 * * *")
            .machine(&["nas".into()])
            .is_some());
    }

    #[test]
    fn storage_states_map_to_health() {
        let pool = |state: &str| Pool {
            machine: "nas".to_string(),
            name: "tank".to_string(),
            state: state.to_string(),
            size_bytes: None,
            free_bytes: None,
        };
        assert_eq!(pool("online").health(), Health::Up);
        assert_eq!(pool("degraded").health(), Health::Degraded);
        assert_eq!(pool("faulted").health(), Health::Down);
        let disk = Disk {
            machine: "nas".to_string(),
            device: "sda".to_string(),
            model: None,
            capacity_bytes: None,
            smart_passed: Some(true),
            temperature_celsius: Some(35.0),
            reallocated_sectors: Some(0),
            pending_sectors: None,
            power_on_hours: None,
            ..Disk::default()
        };
        assert_eq!(disk.health(), Health::Up);
        let pending = |before| Disk {
            pending_sectors: Some(16),
            pending_before: before,
            ..disk.clone()
        };
        assert_eq!(pending(None).health(), Health::Up, "it stands still");
        assert_eq!(pending(Some(8)).health(), Health::Degraded);
        let worn = Disk {
            reallocated_sectors: Some(8),
            ..disk.clone()
        };
        assert_eq!(worn.health(), Health::Degraded);
        let hot = |celsius| Disk {
            temperature_celsius: Some(celsius),
            ..disk.clone()
        };
        assert_eq!(hot(50.0).health(), Health::Up);
        assert!(hot(50.5).temperature_high());
        assert_eq!(hot(50.5).health(), Health::Up, "marked on the screen only");
        assert_eq!(hot(55.0).health(), Health::Up);
        assert!(hot(55.5).temperature_needs_attention());
        assert_eq!(hot(55.5).health(), Health::Degraded);
        assert_eq!(hot(60.0).health(), Health::Degraded);
        assert!(hot(60.5).temperature_failed());
        assert_eq!(hot(60.5).health(), Health::Down);
        let unread = Disk {
            smart_passed: None,
            temperature_celsius: Some(56.0),
            ..disk.clone()
        };
        assert_eq!(unread.health(), Health::Degraded);
        let failed = Disk {
            smart_passed: Some(false),
            ..disk
        };
        assert_eq!(failed.health(), Health::Down);
    }

    #[test]
    fn one_machine_has_one_state_from_every_source() {
        use crate::pool::Connectivity;
        let facts = |monitor, node, agent, age| MachineFacts {
            monitor,
            node,
            agent,
            reading_age: age,
        };
        let up = Health::Up;
        let down = Health::Down;
        // A missing reading does not make a machine that is in the cluster down.
        let cluster = machine_state(facts(Some(down), Some(true), None, Some(90)));
        assert_eq!(cluster.health, up);
        assert!(cluster.unmeasured);
        assert_eq!(cluster.since, Some(90));
        // The agent that still reports it says the same.
        let agent = machine_state(facts(
            Some(down),
            None,
            Some(Connectivity::Online),
            Some(90),
        ));
        assert_eq!(agent.health, up);
        assert!(agent.unmeasured);
        // With its reading it is up and measured.
        let measured = machine_state(facts(Some(up), Some(false), None, Some(10)));
        assert_eq!(
            (measured.health, measured.unmeasured, measured.since),
            (up, false, None)
        );
        // An old reading no longer speaks of now.
        let old = machine_state(facts(
            Some(up),
            None,
            None,
            Some(MACHINE_READING_STANDS + 1),
        ));
        assert_eq!((old.health, old.unmeasured), (Health::Unknown, false));
        assert_eq!(old.since, Some(MACHINE_READING_STANDS + 1));
        // Nothing says it is up and something says it is down.
        assert_eq!(
            machine_state(facts(Some(down), None, None, None)).health,
            down
        );
        assert_eq!(
            machine_state(facts(None, Some(false), None, None)).health,
            down
        );
        assert_eq!(
            machine_state(facts(None, None, Some(Connectivity::Offline), None)).health,
            down
        );
        assert_eq!(
            machine_state(facts(None, None, Some(Connectivity::Stale), Some(40))).health,
            Health::Degraded
        );
        let unknown = machine_state(facts(None, None, None, Some(30)));
        assert_eq!((unknown.health, unknown.since), (Health::Unknown, Some(30)));
    }

    #[test]
    fn a_service_follows_its_check_then_its_reading_or_workload() {
        let now = 1_798_761_600 + 30;
        let check = |healthy, at: Option<&str>, every| Check {
            group: "g".into(),
            name: "s".into(),
            healthy,
            response_ms: Some(8),
            checked_at: at.map(str::to_string),
            every_seconds: every,
        };
        let workload = |ready| Workload {
            source: "cluster".into(),
            scope: "apps".into(),
            name: "s".into(),
            kind: WorkloadKind::Service,
            ready,
            desired: 1,
            verbs: Vec::new(),
            rollout: None,
        };
        let facts = |reading, check, workload| ServiceFacts {
            reading,
            check,
            workload,
            now,
        };
        let fresh = check(true, Some("2027-01-01T00:00:00Z"), Some(60));
        let state = service_state(facts(Some(Health::Down), Some(&fresh), None));
        assert_eq!((state.health, state.checked), (Health::Up, true));
        assert_eq!(state.checked_at.as_deref(), Some("2027-01-01T00:00:00Z"));
        let failing = check(false, Some("2027-01-01T00:00:00Z"), Some(60));
        assert_eq!(
            service_state(facts(Some(Health::Up), Some(&failing), None)).health,
            Health::Down
        );
        let old = check(true, Some("2026-12-31T20:00:00Z"), Some(60));
        let stale = service_state(facts(Some(Health::Up), Some(&old), None));
        assert_eq!((stale.health, stale.checked), (Health::Unknown, true));
        assert!(stale.since.is_some());
        let stopped = workload(0);
        let reading = service_state(facts(Some(Health::Up), None, Some(&stopped)));
        assert_eq!((reading.health, reading.checked), (Health::Up, true));
        let down = service_state(facts(None, None, Some(&stopped)));
        assert_eq!((down.health, down.checked), (Health::Down, true));
        let none = service_state(facts(None, None, None));
        assert_eq!((none.health, none.checked), (Health::Unknown, false));
    }

    #[test]
    fn the_model_survives_a_json_round_trip() {
        let machine = Machine {
            name: "node-1".to_string(),
            instance: "10.0.0.11:9100".to_string(),
            up: true,
            cpu_percent: Some(12.5),
            memory_percent: None,
            memory_total_bytes: Some(16 * 1024 * 1024 * 1024),
            root_avail_bytes: Some(1),
            root_size_bytes: Some(2),
        };
        let json = serde_json::to_string(&machine).unwrap();
        assert_eq!(serde_json::from_str::<Machine>(&json).unwrap(), machine);

        let model = Model {
            id: "org/model".to_string(),
            ..Model::default()
        };
        let json = serde_json::to_string(&model).unwrap();
        assert_eq!(json, r#"{"id":"org/model","owner":null,"url":null}"#);
        assert_eq!(serde_json::from_str::<Model>(&json).unwrap(), model);

        let outcome = DnsOutcome::Addresses(vec!["10.0.0.2".to_string()]);
        let json = serde_json::to_string(&outcome).unwrap();
        assert_eq!(serde_json::from_str::<DnsOutcome>(&json).unwrap(), outcome);
    }
}
