//! Ports: what paapeOS needs from the outside world.
//!
//! Each trait is implemented by one or more providers (`paapeos-providers`).
//! A module works with whatever provider is configured; none of them is
//! required, and a missing one shows as [`Section::NotConfigured`].
//!
//! The **read** ports ([`MachineProvider`] to [`AppProber`]) are what every
//! screen is built from. The **write** ports ([`WorkloadControl`],
//! [`StateStore`], [`AuditLog`]) are declared for the release that adds
//! actions behind sign-in, and have no implementation yet.
//!
//! Every method is `async` through [`async_trait`](crate::async_trait), and
//! every implementation must be `Send + Sync`: the use cases call ports
//! concurrently, each under a time limit.
//!
//! # Examples
//!
//! A read port implemented over fixed data, as the tests do:
//!
//! ```
//! use paapeos_core::async_trait;
//! use paapeos_core::model::Check;
//! use paapeos_core::ports::{CheckProvider, ProviderResult};
//!
//! struct AlwaysGreen;
//!
//! #[async_trait]
//! impl CheckProvider for AlwaysGreen {
//!     async fn checks(&self) -> ProviderResult<Vec<Check>> {
//!         Ok(vec![Check {
//!             group: "web".into(),
//!             name: "homepage".into(),
//!             healthy: true,
//!             response_ms: Some(12),
//!             checked_at: None,
//!         }])
//!     }
//! }
//! ```
//!
//! [`Section::NotConfigured`]: crate::Section::NotConfigured

use crate::model::{
    Alert, App, AuditEvent, Check, ClusterNode, DnsOutcome, Filesystem, Health, Library, Machine,
    Model, Playback, Repository, VaultStatus, Volume, Workload, WorkloadRef,
};
use async_trait::async_trait;
use std::sync::Arc;

/// Why a provider could not give what was asked.
///
/// Each variant carries a short sentence for people that names the provider
/// (`"gatus: HTTP 500"`) and never a credential. [`Display`](std::fmt::Display)
/// prints that sentence alone.
///
/// # Examples
///
/// ```
/// use paapeos_core::ports::ProviderError;
///
/// let error = ProviderError::Unauthorized("forgejo: HTTP 401".into());
/// assert_eq!(error.kind(), "unauthorized");
/// assert_eq!(error.to_string(), "forgejo: HTTP 401");
/// assert!(!error.is_transient());
/// assert!(ProviderError::Timeout("plex: timed out".into()).is_transient());
/// ```
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ProviderError {
    /// The provider did not answer within the time limit.
    #[error("{0}")]
    Timeout(String),
    /// The provider refused the credentials paapeOS sent, or sent none.
    #[error("{0}")]
    Unauthorized(String),
    /// The provider does not have what was asked for.
    #[error("{0}")]
    NotFound(String),
    /// The provider could not be reached, or failed to answer.
    #[error("{0}")]
    Unreachable(String),
    /// The provider answered with something paapeOS cannot read, or paapeOS
    /// is configured in a way that cannot work (a missing token file).
    #[error("{0}")]
    Invalid(String),
    /// The provider does not offer this operation.
    #[error("{0}")]
    Unsupported(String),
}

impl ProviderError {
    /// The sentence for people, without the kind.
    #[must_use]
    pub fn message(&self) -> &str {
        match self {
            ProviderError::Timeout(message)
            | ProviderError::Unauthorized(message)
            | ProviderError::NotFound(message)
            | ProviderError::Unreachable(message)
            | ProviderError::Invalid(message)
            | ProviderError::Unsupported(message) => message,
        }
    }

    /// The kind of error as a stable `snake_case` word, for clients and logs.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            ProviderError::Timeout(_) => "timeout",
            ProviderError::Unauthorized(_) => "unauthorized",
            ProviderError::NotFound(_) => "not_found",
            ProviderError::Unreachable(_) => "unreachable",
            ProviderError::Invalid(_) => "invalid",
            ProviderError::Unsupported(_) => "unsupported",
        }
    }

    /// Whether asking again later may succeed without any change.
    #[must_use]
    pub fn is_transient(&self) -> bool {
        matches!(
            self,
            ProviderError::Timeout(_) | ProviderError::Unreachable(_)
        )
    }
}

/// What every port method returns.
pub type ProviderResult<T> = Result<T, ProviderError>;

/// Machines and their filesystems, from a metrics system.
#[async_trait]
pub trait MachineProvider: Send + Sync {
    /// Every machine that reports metrics, sorted by name, including the ones
    /// that stopped reporting (`up: false`).
    ///
    /// # Errors
    ///
    /// A [`ProviderError`] when the metrics system cannot be asked or its
    /// answer cannot be read.
    async fn machines(&self) -> ProviderResult<Vec<Machine>>;

    /// Every real filesystem of every machine, sorted by machine and mount point.
    ///
    /// # Errors
    ///
    /// As [`MachineProvider::machines`].
    async fn filesystems(&self) -> ProviderResult<Vec<Filesystem>>;
}

/// Alerts that are firing.
#[async_trait]
pub trait AlertProvider: Send + Sync {
    /// The alerts firing now, after the provider's own filters.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`] when the alert manager cannot be asked.
    async fn alerts(&self) -> ProviderResult<Vec<Alert>>;
}

/// Results of health checks.
#[async_trait]
pub trait CheckProvider: Send + Sync {
    /// The latest result of every check.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`] when the health-check tool cannot be asked.
    async fn checks(&self) -> ProviderResult<Vec<Check>>;
}

/// A container cluster: its nodes, its workloads, the apps it exposes.
#[async_trait]
pub trait ClusterProvider: Send + Sync {
    /// The nodes of the cluster.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`] when the cluster's API cannot be asked.
    async fn nodes(&self) -> ProviderResult<Vec<ClusterNode>>;

    /// Every long-running workload, with its ready and desired replicas.
    ///
    /// # Errors
    ///
    /// As [`ClusterProvider::nodes`].
    async fn workloads(&self) -> ProviderResult<Vec<Workload>>;

    /// Web apps the cluster exposes. Health is left as `Unknown`.
    ///
    /// # Errors
    ///
    /// As [`ClusterProvider::nodes`].
    async fn exposed_apps(&self) -> ProviderResult<Vec<App>>;
}

/// Replicated storage volumes.
#[async_trait]
pub trait VolumeProvider: Send + Sync {
    /// Every volume, with its state and robustness.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`] when the storage system cannot be asked.
    async fn volumes(&self) -> ProviderResult<Vec<Volume>>;
}

/// A source of machine-learning models: a model server or a hub.
#[async_trait]
pub trait ModelProvider: Send + Sync {
    /// Human-readable name of the source, shown as the list heading.
    fn name(&self) -> String;

    /// The models the source holds or serves.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`] when the source cannot be asked.
    async fn models(&self) -> ProviderResult<Vec<Model>>;
}

/// A password vault. Only its status: paapeOS never reads secrets.
#[async_trait]
pub trait VaultProvider: Send + Sync {
    /// Whether the vault answers, and its version when it says.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`] when the vault does not answer.
    async fn status(&self) -> ProviderResult<VaultStatus>;
}

/// A code host.
#[async_trait]
pub trait CodeProvider: Send + Sync {
    /// Human-readable name of the code host, shown as the list heading.
    fn name(&self) -> String;

    /// Repositories, most recently updated first.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`] when the code host cannot be asked.
    async fn repositories(&self) -> ProviderResult<Vec<Repository>>;
}

/// A media server.
#[async_trait]
pub trait MediaProvider: Send + Sync {
    /// Human-readable name of the media server, shown as the heading.
    fn name(&self) -> String;

    /// The server's libraries.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`] when the server cannot be asked.
    async fn libraries(&self) -> ProviderResult<Vec<Library>>;

    /// What the server is playing right now.
    ///
    /// # Errors
    ///
    /// As [`MediaProvider::libraries`].
    async fn playing(&self) -> ProviderResult<Vec<Playback>>;
}

/// Asks DNS servers for names. Built in, not a capability of a service.
#[async_trait]
pub trait DnsClient: Send + Sync {
    /// Asks the DNS server at `server` (an IP address, optionally with a port)
    /// for the IPv4 addresses of `name`.
    ///
    /// Never fails: a server that does not answer is a
    /// [`DnsOutcome::Failed`], which is itself what the network screen shows.
    async fn lookup(&self, server: &str, name: &str) -> DnsOutcome;
}

/// Checks whether a web app answers. Built in, not a capability of a service.
#[async_trait]
pub trait AppProber: Send + Sync {
    /// Whether the app at `url` answers.
    ///
    /// Never fails: an app that does not answer is [`Health::Down`].
    async fn probe(&self, url: &str) -> Health;
}

/// Changes the state of cluster workloads. A **write** port.
///
/// paapeOS reads by default (ADR 1). An implementation of this trait must
/// only be reachable behind sign-in, and every call must be recorded in an
/// [`AuditLog`], whatever its outcome. Nothing implements it yet: it fixes
/// the contract the first actions will use.
///
/// # Examples
///
/// ```
/// use paapeos_core::async_trait;
/// use paapeos_core::model::WorkloadRef;
/// use paapeos_core::ports::{ProviderError, ProviderResult, WorkloadControl};
///
/// /// Refuses everything: what a read-only installation plugs in.
/// struct ReadOnly;
///
/// #[async_trait]
/// impl WorkloadControl for ReadOnly {
///     async fn restart(&self, workload: &WorkloadRef) -> ProviderResult<()> {
///         Err(ProviderError::Unsupported(format!("{workload}: read-only")))
///     }
/// }
/// ```
#[async_trait]
pub trait WorkloadControl: Send + Sync {
    /// Restarts every replica of `workload`, one at a time, the way a
    /// rolling restart does. Returns once the restart is requested, not when
    /// it is finished.
    ///
    /// # Errors
    ///
    /// [`ProviderError::NotFound`] when the workload does not exist,
    /// [`ProviderError::Unauthorized`] when paapeOS's own credentials may
    /// not restart it, [`ProviderError::Unsupported`] when the workload kind
    /// cannot be restarted, and the other variants when the cluster cannot be
    /// asked.
    async fn restart(&self, workload: &WorkloadRef) -> ProviderResult<()>;
}

/// Small pieces of state paapeOS keeps between runs. A **write** port.
///
/// Keys are short slash-separated paths, such as `prefs/lang` or
/// `cache/services`; values are opaque bytes the caller encodes. The store is
/// not meant for secrets nor for large data.
///
/// # Examples
///
/// ```
/// use paapeos_core::async_trait;
/// use paapeos_core::ports::{ProviderResult, StateStore};
/// use std::collections::BTreeMap;
/// use std::sync::Mutex;
///
/// /// Keeps everything in memory: enough for tests.
/// #[derive(Default)]
/// struct InMemory(Mutex<BTreeMap<String, Vec<u8>>>);
///
/// #[async_trait]
/// impl StateStore for InMemory {
///     async fn get(&self, key: &str) -> ProviderResult<Option<Vec<u8>>> {
///         Ok(self.0.lock().unwrap().get(key).cloned())
///     }
///     async fn put(&self, key: &str, value: Vec<u8>) -> ProviderResult<()> {
///         self.0.lock().unwrap().insert(key.to_string(), value);
///         Ok(())
///     }
///     async fn delete(&self, key: &str) -> ProviderResult<()> {
///         self.0.lock().unwrap().remove(key);
///         Ok(())
///     }
///     async fn keys(&self, prefix: &str) -> ProviderResult<Vec<String>> {
///         let map = self.0.lock().unwrap();
///         Ok(map.keys().filter(|k| k.starts_with(prefix)).cloned().collect())
///     }
/// }
/// ```
#[async_trait]
pub trait StateStore: Send + Sync {
    /// The value stored under `key`, or `None` when there is none.
    ///
    /// # Errors
    ///
    /// When the store cannot be read.
    async fn get(&self, key: &str) -> ProviderResult<Option<Vec<u8>>>;

    /// Stores `value` under `key`, replacing what was there.
    ///
    /// # Errors
    ///
    /// When the store cannot be written.
    async fn put(&self, key: &str, value: Vec<u8>) -> ProviderResult<()>;

    /// Removes `key`. Removing a key that does not exist is not an error.
    ///
    /// # Errors
    ///
    /// When the store cannot be written.
    async fn delete(&self, key: &str) -> ProviderResult<()>;

    /// Every key that starts with `prefix`, sorted.
    ///
    /// # Errors
    ///
    /// When the store cannot be read.
    async fn keys(&self, prefix: &str) -> ProviderResult<Vec<String>>;
}

/// The record of who did what. A **write** port, append-only.
///
/// Every action that changes something is recorded before its result is
/// returned to whoever asked, including refused and failed ones.
///
/// # Examples
///
/// ```
/// use paapeos_core::async_trait;
/// use paapeos_core::model::AuditEvent;
/// use paapeos_core::ports::{AuditLog, ProviderResult};
/// use std::sync::Mutex;
///
/// #[derive(Default)]
/// struct InMemory(Mutex<Vec<AuditEvent>>);
///
/// #[async_trait]
/// impl AuditLog for InMemory {
///     async fn record(&self, event: AuditEvent) -> ProviderResult<()> {
///         self.0.lock().unwrap().push(event);
///         Ok(())
///     }
///     async fn recent(&self, limit: usize) -> ProviderResult<Vec<AuditEvent>> {
///         let events = self.0.lock().unwrap();
///         Ok(events.iter().rev().take(limit).cloned().collect())
///     }
/// }
/// ```
#[async_trait]
pub trait AuditLog: Send + Sync {
    /// Appends one event. Events are never changed nor removed.
    ///
    /// # Errors
    ///
    /// When the event cannot be stored. The caller must then not report the
    /// action as done: an action that cannot be audited is not carried out.
    async fn record(&self, event: AuditEvent) -> ProviderResult<()>;

    /// The last `limit` events, newest first.
    ///
    /// # Errors
    ///
    /// When the log cannot be read.
    async fn recent(&self, limit: usize) -> ProviderResult<Vec<AuditEvent>>;
}

/// The providers that are plugged in. `None` or empty means "not configured".
///
/// The composition root fills it from the service registry and hands it to
/// the use cases. Capabilities that [`many`](crate::service::Capability::many)
/// services may provide are lists; the others take one provider.
///
/// # Examples
///
/// ```
/// use paapeos_core::ports::Providers;
///
/// let nothing = Providers::default();
/// assert!(nothing.machines.is_none() && nothing.models.is_empty());
/// ```
#[derive(Clone, Default)]
pub struct Providers {
    /// Machines and filesystems.
    pub machines: Option<Arc<dyn MachineProvider>>,
    /// Firing alerts.
    pub alerts: Option<Arc<dyn AlertProvider>>,
    /// Health checks.
    pub checks: Option<Arc<dyn CheckProvider>>,
    /// The container cluster.
    pub cluster: Option<Arc<dyn ClusterProvider>>,
    /// Replicated volumes.
    pub volumes: Option<Arc<dyn VolumeProvider>>,
    /// Every model source, in configuration order.
    pub models: Vec<Arc<dyn ModelProvider>>,
    /// The password vault.
    pub vault: Option<Arc<dyn VaultProvider>>,
    /// What checks whether apps and services answer.
    pub prober: Option<Arc<dyn AppProber>>,
    /// What resolves names on each DNS server.
    pub dns: Option<Arc<dyn DnsClient>>,
    /// Every code host, in configuration order.
    pub code: Vec<Arc<dyn CodeProvider>>,
    /// Every media server, in configuration order.
    pub media: Vec<Arc<dyn MediaProvider>>,
}
