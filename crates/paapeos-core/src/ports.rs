//! Ports: what paapeOS needs from the outside world.
//!
//! Each trait is implemented by one or more providers. A module works with
//! whatever provider is configured; none of them is required.

use crate::model::{
    Alert, App, AuditEvent, Check, ClusterNode, DnsOutcome, Filesystem, Health, Library, Machine,
    Model, Playback, Repository, VaultStatus, Volume, Workload, WorkloadRef,
};
use async_trait::async_trait;
use std::sync::Arc;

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
    pub fn is_transient(&self) -> bool {
        matches!(
            self,
            ProviderError::Timeout(_) | ProviderError::Unreachable(_)
        )
    }
}

pub type ProviderResult<T> = Result<T, ProviderError>;

#[async_trait]
pub trait MachineProvider: Send + Sync {
    async fn machines(&self) -> ProviderResult<Vec<Machine>>;
    async fn filesystems(&self) -> ProviderResult<Vec<Filesystem>>;
}

#[async_trait]
pub trait AlertProvider: Send + Sync {
    async fn alerts(&self) -> ProviderResult<Vec<Alert>>;
}

#[async_trait]
pub trait CheckProvider: Send + Sync {
    async fn checks(&self) -> ProviderResult<Vec<Check>>;
}

#[async_trait]
pub trait ClusterProvider: Send + Sync {
    async fn nodes(&self) -> ProviderResult<Vec<ClusterNode>>;
    async fn workloads(&self) -> ProviderResult<Vec<Workload>>;
    /// Web apps the cluster exposes. Health is left as `Unknown`.
    async fn exposed_apps(&self) -> ProviderResult<Vec<App>>;
}

#[async_trait]
pub trait VolumeProvider: Send + Sync {
    async fn volumes(&self) -> ProviderResult<Vec<Volume>>;
}

#[async_trait]
pub trait ModelProvider: Send + Sync {
    /// Human-readable name of the source, shown as the list heading.
    fn name(&self) -> String;
    async fn models(&self) -> ProviderResult<Vec<Model>>;
}

#[async_trait]
pub trait VaultProvider: Send + Sync {
    async fn status(&self) -> ProviderResult<VaultStatus>;
}

#[async_trait]
pub trait CodeProvider: Send + Sync {
    /// Human-readable name of the code host, shown as the list heading.
    fn name(&self) -> String;
    /// Repositories, most recently updated first.
    async fn repositories(&self) -> ProviderResult<Vec<Repository>>;
}

#[async_trait]
pub trait MediaProvider: Send + Sync {
    /// Human-readable name of the media server, shown as the heading.
    fn name(&self) -> String;
    async fn libraries(&self) -> ProviderResult<Vec<Library>>;
    async fn playing(&self) -> ProviderResult<Vec<Playback>>;
}

#[async_trait]
pub trait DnsClient: Send + Sync {
    /// Asks the DNS server at `server` (an IP address, optionally with a port)
    /// for the IPv4 addresses of `name`.
    async fn lookup(&self, server: &str, name: &str) -> DnsOutcome;
}

#[async_trait]
pub trait AppProber: Send + Sync {
    /// Whether the app at `url` answers.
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
#[derive(Clone, Default)]
pub struct Providers {
    pub machines: Option<Arc<dyn MachineProvider>>,
    pub alerts: Option<Arc<dyn AlertProvider>>,
    pub checks: Option<Arc<dyn CheckProvider>>,
    pub cluster: Option<Arc<dyn ClusterProvider>>,
    pub volumes: Option<Arc<dyn VolumeProvider>>,
    pub models: Vec<Arc<dyn ModelProvider>>,
    pub vault: Option<Arc<dyn VaultProvider>>,
    pub prober: Option<Arc<dyn AppProber>>,
    pub dns: Option<Arc<dyn DnsClient>>,
    pub code: Vec<Arc<dyn CodeProvider>>,
    pub media: Vec<Arc<dyn MediaProvider>>,
}
