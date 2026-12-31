//! The aggregates of the JSON API: what each module of the server answers.
//!
//! These are the types `GET /api/v1/<module>` writes and a client reads back
//! (`paapeos-client` does). They live in the core, not in `paapeos-app`, so a
//! client depends on `paapeos-core` alone and the types fall under the same
//! stability policy as the rest of the core (ADR 3,
//! `docs/adr/0003-core-as-a-stable-api.md`): enums that may grow are
//! `#[non_exhaustive]` and read a value they do not know as a fallback
//! variant instead of failing the whole answer.
//!
//! `paapeos-app` builds them and re-exports them under their old paths. The
//! machine pool's bodies are in [`pool`].

use crate::model::{
    Agent, Alert, App, Backup, Bandwidth, Check, ClusterNode, Disk, DnsName, DnsResolver,
    Downloads, Filesystem, Health, HealthSample, Indexers, IngressRoute, Jobs, Library,
    LoadBalancer, LostAlert, Machine, Model, Module, NetHealthStatus, OnPurpose, Playback, Pool,
    PortStatus, Repository, Requests, SpeedTestResult, SpeedTestStatus, SpeedTests, Subtitles,
    VaultStatus, Volume, VolumeClaim, Wanted, Workload,
};
use crate::read_at::ReadAt;
use crate::section::SourceOutcome;
use crate::service::ServiceStatus;
use crate::workload::WorkloadSuggestion;
use crate::Section;
use serde::{Deserialize, Serialize};

pub mod actions;
pub mod apps;
pub mod commands;
pub mod comms;
pub mod pool;

/// What kind of problem an [`Attention`] item is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum AttentionKind {
    /// A firing alert.
    Alert,
    /// A health check that is not passing.
    Check,
    /// A machine that is down or short of disk, memory or processor.
    Machine,
    /// An app that does not answer at its address.
    App,
    /// An AI agent that does not answer.
    Agent,
    /// DNS servers that disagree, or a name that does not resolve.
    Dns,
    /// A provider that failed to answer.
    Provider,
    /// A scheduled job whose last run failed, or a failed run of a job.
    Job,
    /// A storage pool that is not online, or a disk whose SMART check failed.
    Storage,
    /// A workload whose instances are not running well; the item points
    /// at what to do.
    Workload,
    /// A certificate of the house that ended, or ends soon.
    Certificate,
    /// An application that is to ask for this server's sign-in and can be
    /// reached without it (ADR 85).
    SignIn,
    /// A kind this build does not know, sent by a newer server. The kernel
    /// never uses it.
    #[serde(other)]
    Other,
}

impl AttentionKind {
    /// The translation key of what kind of problem this is.
    pub fn text_key(self) -> &'static str {
        match self {
            AttentionKind::Alert => "attention.alert",
            AttentionKind::Check => "attention.check",
            AttentionKind::Machine => "attention.machine",
            AttentionKind::App => "attention.app",
            AttentionKind::Agent => "attention.agent",
            AttentionKind::Dns => "attention.dns",
            AttentionKind::Provider => "attention.provider",
            AttentionKind::Job => "attention.job",
            AttentionKind::Storage => "attention.storage",
            AttentionKind::Workload => "attention.workload",
            AttentionKind::Certificate => "attention.certificate",
            AttentionKind::SignIn => "attention.sign_in",
            AttentionKind::Other => "attention.other",
        }
    }
}

/// Something that needs a person, with where to look at it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Attention {
    /// What kind of problem it is.
    pub kind: AttentionKind,
    /// How bad it is: [`Health::Degraded`] or [`Health::Down`].
    pub severity: Health,
    /// What is affected, such as a machine or alert name.
    pub title: String,
    /// What is wrong with it, in the provider's words.
    pub detail: String,
    /// The module where it can be looked at.
    pub module: Module,
    /// For a workload: which one, why, and the suggested action.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<WorkloadSuggestion>,
    /// The id of the service it is about or that reported it, when there is
    /// one: only who may read that service is told of it (ADR 49).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// What names it in `attention_stop`: the same for one thing that
    /// several sources say has stopped. Empty from an older server.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    /// When it began, RFC 3339, when its source says. How long it lasts is
    /// counted from here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<String>,
    /// When its source last said so, RFC 3339, when that source no longer
    /// answers: it is then neither failing nor fine, and `severity` is
    /// [`Health::Unknown`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub known_until: Option<String>,
    /// The names other sources gave this same failure: the alert that fires
    /// for it, the service that saw it too.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub told_by: Vec<String>,
    /// What a common cause affects, such as the services on a machine or a
    /// store whose failure explains them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub affects: Vec<String>,
    /// The symptoms of one problem shown together in its one card.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub symptoms: Vec<String>,
}

/// Nothing yet, of a kind nobody knows: what an item that says less leaves
/// out.
impl Default for Attention {
    fn default() -> Attention {
        Attention {
            kind: AttentionKind::Other,
            severity: Health::Unknown,
            title: String::new(),
            detail: String::new(),
            module: Module::Overview,
            suggestion: None,
            source: None,
            id: String::new(),
            since: None,
            known_until: None,
            told_by: Vec::new(),
            affects: Vec::new(),
            symptoms: Vec::new(),
        }
    }
}

/// How many health checks pass, out of how many.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CheckSummary {
    /// Checks that pass, and ran lately enough to say so.
    pub healthy: usize,
    /// Every check.
    pub total: usize,
}

/// The overview module: the whole homelab at a glance.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Overview {
    /// The worst health of everything below.
    pub health: Health,
    /// What needs a person, worst first.
    pub attention: Vec<Attention>,
    /// How many health checks pass.
    pub checks: Section<CheckSummary>,
    /// Every machine with its load.
    pub machines: Section<Vec<Machine>>,
    /// Every app with whether it answers.
    pub apps: Section<Vec<App>>,
    /// How each source answered, when the parts above join several
    /// services; one failing source does not hide the others (ADR 24).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<SourceOutcome>,
    /// What an operator said was stopped on purpose: it is not in
    /// `attention` and does not count in `health`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub on_purpose: Vec<OnPurpose>,
    /// When it was read; absent from an older server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read: Option<ReadAt>,
}

/// What every configured DNS server answers for every name that matters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Dns {
    /// The DNS servers asked, from `[network] resolvers`.
    pub resolvers: Vec<DnsResolver>,
    /// Each name with every server's answer.
    pub names: Vec<DnsName>,
}

/// The network module: DNS, load balancer addresses and HTTP routes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Network {
    /// What each DNS server answers; not configured without resolvers.
    pub dns: Section<Dns>,
    /// Cluster services with an address of their own.
    pub load_balancers: Section<Vec<LoadBalancer>>,
    /// HTTP routes into the cluster.
    pub ingresses: Section<Vec<IngressRoute>>,
    /// How each source answered, when the parts above join several
    /// services; one failing source does not hide the others (ADR 24).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<SourceOutcome>,
    /// Every DNS filter (ad blocking) and whether it blocks; empty when none
    /// is configured. Details on demand: `GET /api/v1/network/filters/{id}`.
    #[serde(default)]
    pub filters: Vec<crate::network::FilterView>,
    /// Every way into the lab from outside, with its devices and whether
    /// it can work; empty when none is configured.
    #[serde(default)]
    pub access: Vec<crate::network::AccessView>,
    /// Every firewall, with what it leaves open to the outside; empty when
    /// none is configured.
    #[serde(default)]
    pub firewalls: Vec<crate::network::FirewallView>,
    /// When it was read; absent from an older server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read: Option<ReadAt>,
}

/// One source of a networking list (bandwidth or speed tests) and what it
/// said.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetSource<T> {
    /// The source's name, as configured.
    pub name: String,
    /// What it said.
    pub data: Section<T>,
}

/// The built-in, scheduled speed test of paapeOS: whether it is enabled,
/// running and when it runs next, with its kept history, newest first.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BuiltinSpeedTest {
    /// The schedule and whether a run is in progress.
    pub status: SpeedTestStatus,
    /// The kept results, newest first.
    #[serde(default)]
    pub results: Vec<SpeedTestResult>,
}

/// The networking module: probed ports and health checks, interface
/// throughput, the built-in speed test and external speed test results.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Networking {
    /// The declared TCP ports and whether they accept a connection.
    pub ports: Section<Vec<PortStatus>>,
    /// The declared network health checks and what the probe saw.
    pub health: Section<Vec<NetHealthStatus>>,
    /// Interface throughput from every source, in configuration order.
    #[serde(default)]
    pub bandwidth: Vec<NetSource<Bandwidth>>,
    /// Speed test results from every external source, in configuration order.
    #[serde(default)]
    pub speed_tests: Vec<NetSource<SpeedTests>>,
    /// The built-in speed test and its kept results.
    #[serde(default)]
    pub builtin_speedtest: BuiltinSpeedTest,
    /// When it was read; absent from an older server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read: Option<ReadAt>,
}

impl Default for Networking {
    fn default() -> Self {
        Networking {
            ports: Section::NotConfigured,
            health: Section::NotConfigured,
            bandwidth: Vec::new(),
            speed_tests: Vec::new(),
            builtin_speedtest: BuiltinSpeedTest::default(),
            read: None,
        }
    }
}

/// The infrastructure module: machines, cluster nodes, workloads and jobs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Infra {
    /// Every machine with its load.
    pub machines: Section<Vec<Machine>>,
    /// The cluster's nodes.
    pub nodes: Section<Vec<ClusterNode>>,
    /// Every workload of every source, with its instances.
    pub workloads: Section<Vec<Workload>>,
    /// Scheduled jobs (backups, repairs) and failed runs.
    pub jobs: Section<Jobs>,
    /// How each source answered, when the parts above join several
    /// services; one failing source does not hide the others (ADR 24).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<SourceOutcome>,
    /// When it was read; absent from an older server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read: Option<ReadAt>,
}

/// The storage module: file systems, pools, disks, claims and volumes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Storage {
    /// Mounted file systems of every machine, fullest first.
    pub filesystems: Section<Vec<Filesystem>>,
    /// Storage pools, such as ZFS pools; empty without pool metrics.
    pub pools: Section<Vec<Pool>>,
    /// Disks with a SMART report; empty without SMART metrics.
    pub disks: Section<Vec<Disk>>,
    /// Storage claims of the cluster, of every storage class.
    pub claims: Section<Vec<VolumeClaim>>,
    /// Replicated volumes, such as Longhorn's.
    pub volumes: Section<Vec<Volume>>,
    /// The scheduled jobs that copy data, with their last success.
    #[serde(default)]
    pub backups: Section<Vec<Backup>>,
    /// How each source answered, when the parts above join several
    /// services; one failing source does not hide the others (ADR 24).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<SourceOutcome>,
    /// When it was read; absent from an older server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read: Option<ReadAt>,
}

/// The health of a check over the last day, oldest sample first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckHistory {
    /// The check's group.
    pub group: String,
    /// The check's name.
    pub name: String,
    /// Its samples, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub samples: Vec<HealthSample>,
}

/// The monitoring module: firing alerts and health checks.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Monitoring {
    /// What needs a person, grouped as in the overview (ADR 63): alerts,
    /// checks, machines, stores, jobs and the rest, stopped first.
    #[serde(default)]
    pub attention: Vec<Attention>,
    /// Firing alerts, most severe first.
    pub alerts: Section<Vec<Alert>>,
    /// Health checks, failing first.
    pub checks: Section<Vec<Check>>,
    /// What is kept of each check's health over the last day, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub check_history: Vec<CheckHistory>,
    /// How each source answered, when the parts above join several
    /// services; one failing source does not hide the others (ADR 24).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<SourceOutcome>,
    /// Alerts whose source no longer answers: neither firing nor over.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_known: Vec<LostAlert>,
    /// What an operator said was stopped on purpose: its alerts are not in
    /// `alerts`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub on_purpose: Vec<OnPurpose>,
    /// When it was read; absent from an older server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read: Option<ReadAt>,
}

/// One model server or hub, the models it lists and what it is fetching.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelSource {
    /// The source's name, as configured.
    pub name: String,
    /// Where people open it, when it has pages of its own. Absent from
    /// servers before 0.10.
    #[serde(default)]
    pub url: Option<String>,
    /// Its models.
    pub models: Section<Vec<Model>>,
    /// What it is fetching: not configured for a source without a queue.
    /// Servers before 0.10 do not send it; it then reads as not configured.
    #[serde(default = "not_configured")]
    pub transfers: Section<crate::model::ModelTransfers>,
}

/// What a section a server did not send reads as.
fn not_configured<T>() -> Section<T> {
    Section::NotConfigured
}

/// The models module: every configured model source.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MachineLearning {
    /// Empty when no model source is configured.
    pub sources: Vec<ModelSource>,
    /// When it was read; absent from an older server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read: Option<ReadAt>,
}

/// One code host and its repositories.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CodeHost {
    /// The host's name, as configured.
    pub name: String,
    /// The kind of program it is, for its mark: the adapter that reads it.
    /// Absent from servers before 0.21.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
    /// Its repositories.
    pub repositories: Section<Vec<Repository>>,
}

/// The code module: every configured code host.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Code {
    /// Empty when no code host is configured.
    pub hosts: Vec<CodeHost>,
    /// When it was read; absent from an older server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read: Option<ReadAt>,
}

/// One media server: its libraries and what is playing now.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaServer {
    /// The server's name, as configured.
    pub name: String,
    /// Its libraries with their sizes.
    pub libraries: Section<Vec<Library>>,
    /// What is being played now.
    pub playing: Section<Vec<Playback>>,
    /// The libraries whose titles paapeOS can list, by their ids; absent when
    /// the server has no catalogue here or did not tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog: Option<crate::media_catalog::CatalogSource>,
}

/// One source of a media list (downloads, missing items, requests) and what
/// it said.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaSource<T> {
    /// The source's name, as configured.
    pub name: String,
    /// What it said.
    pub data: Section<T>,
}

/// The media module: servers, downloads, missing items, requests, indexers
/// and subtitles.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Media {
    /// Empty when no media server is configured.
    pub servers: Vec<MediaServer>,
    /// Download clients and media manager queues.
    pub downloads: Vec<MediaSource<Downloads>>,
    /// What media managers are missing.
    pub wanted: Vec<MediaSource<Wanted>>,
    /// Requests waiting for approval.
    pub requests: Vec<MediaSource<Requests>>,
    /// Indexers of indexer managers, and which ones are failing.
    #[serde(default)]
    pub indexers: Vec<MediaSource<Indexers>>,
    /// Missing subtitles and health of subtitle managers.
    #[serde(default)]
    pub subtitles: Vec<MediaSource<Subtitles>>,
    /// When it was read; absent from an older server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read: Option<ReadAt>,
}

/// The vault module: whether the password vault answers.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Vault {
    /// The vault's address and version.
    pub status: Section<VaultStatus>,
    /// When it was read; absent from an older server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read: Option<ReadAt>,
}

/// Every module at one moment, for a reader that wants the whole picture.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Snapshot {
    /// The overview module.
    pub overview: Overview,
    /// The infrastructure module.
    pub infra: Infra,
    /// The storage module.
    pub storage: Storage,
    /// The network module.
    pub network: Network,
    /// The networking module: ports, health checks, bandwidth and speed tests.
    #[serde(default)]
    pub networking: Networking,
    /// The monitoring module.
    pub monitoring: Monitoring,
    /// The AI agents and whether each answers.
    pub agents: Section<Vec<Agent>>,
    /// The media module.
    pub media: Media,
    /// The code module.
    pub code: Code,
    /// The vault module.
    pub vault: Vault,
    /// Every declared service with its health.
    pub services: Vec<ServiceStatus>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_attention_kind_from_a_newer_server_is_other() {
        let item: Attention = serde_json::from_value(serde_json::json!({
            "kind": "earthquake",
            "severity": "degraded",
            "title": "site",
            "detail": "expires in 3 days",
            "module": "network"
        }))
        .unwrap();
        assert_eq!(item.kind, AttentionKind::Other);
        assert_eq!(item.kind.text_key(), "attention.other");
    }

    #[test]
    fn a_model_source_from_an_older_server_has_no_queue() {
        let source: ModelSource = serde_json::from_value(serde_json::json!({
            "name": "hub",
            "models": {"state": "ready", "data": []}
        }))
        .unwrap();
        assert_eq!(source.url, None);
        assert!(!source.transfers.is_configured());
        let json = serde_json::to_value(&source).unwrap();
        assert_eq!(json["transfers"]["state"], "not_configured");
    }

    #[test]
    fn a_transfer_in_a_state_this_build_does_not_know_still_reads() {
        let source: ModelSource = serde_json::from_value(serde_json::json!({
            "name": "hub",
            "url": "https://hub.example.org",
            "models": {"state": "ready", "data": []},
            "transfers": {"state": "ready", "data": {
                "items": [{"model": "example/tiny-model", "file": null, "state": "verifying",
                           "done_bytes": null, "total_bytes": null, "bytes_per_second": null,
                           "eta_seconds": null, "issue": null, "finished_at": null, "url": null}],
                "running": 0, "queued": 0, "deferred": 0, "failed": 0, "done": 0,
                "total": 1, "complete": true
            }}
        }))
        .unwrap();
        let transfers = source.transfers.ready().unwrap();
        assert_eq!(
            transfers.items[0].state,
            crate::model::ModelTransferState::Unknown
        );
    }
}
