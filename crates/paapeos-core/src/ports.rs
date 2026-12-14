//! Ports: what paapeOS needs from the outside world.
//!
//! Each trait is implemented by one or more providers. A module works with
//! whatever provider is configured; none of them is required.

use crate::model::{
    Alert, App, Check, ClusterNode, DnsOutcome, Filesystem, Health, Library, Machine, Model,
    Playback, Repository, VaultStatus, Volume, Workload,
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
