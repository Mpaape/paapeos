//! Ports: what paapeOS needs from the outside world.
//!
//! Each trait is implemented by one or more providers (`paapeos-providers`).
//! A module works with whatever provider is configured; none of them is
//! required, and a missing one shows as [`Section::NotConfigured`].
//!
//! The **read** ports ([`MachineProvider`] to [`AppProber`]) are what every
//! screen is built from. The **write** ports ([`WorkloadControl`],
//! [`StateStore`], [`AuditLog`], [`SessionStore`], [`HealthHistory`],
//! [`MeasureHistory`]) carry
//! out actions and keep paapeOS's own state; the use cases only reach them
//! for a caller who may, and record every action (ADR 4). The pool's ports
//! ([`MachineRegistry`], [`TaskStore`], [`TaskRunner`]) and the [`Clock`]
//! serve the machine pool (ADR 9).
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
//!             every_seconds: None,
//!         }])
//!     }
//! }
//! ```
//!
//! [`Section::NotConfigured`]: crate::Section::NotConfigured

use crate::apps::{AppId, AppRecord, ManifestRevision};
use crate::events::{Event, EventKind, EventPage, Notification, Topic};
use crate::model::{
    Alert, App, AuditEvent, Bandwidth, Check, ClusterNode, Disk, DnsOutcome, Downloads, Filesystem,
    Health, HealthSample, Indexers, IngressRoute, Jobs, Library, LoadBalancer, Machine, Model,
    Playback, Pool, ProbeOutcome, Repository, Requests, SpeedTestResult, SpeedTests, Subtitles,
    VaultStatus, Volume, VolumeClaim, Wanted, Workload, WorkloadKind, WorkloadRef,
};
use crate::pool;
use crate::session::SessionRecord;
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
    /// Evidence for the infrastructure graph, limited to resources this
    /// provider can see. The caller attaches its configured source id.
    ///
    /// # Errors
    /// Unsupported when the provider has no relationship data.
    async fn relations(&self) -> ProviderResult<Vec<crate::topology::Relation>> {
        Err(ProviderError::Unsupported(
            "no topology observations".into(),
        ))
    }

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

    /// Every storage pool (ZFS and the like) and its state. An empty list
    /// when the metrics system has no pool metrics.
    ///
    /// # Errors
    ///
    /// As [`MachineProvider::machines`]; [`ProviderError::Unsupported`] by
    /// default, which the use cases show as "not configured".
    async fn pools(&self) -> ProviderResult<Vec<Pool>> {
        Err(ProviderError::Unsupported(
            "pools are not supported".to_string(),
        ))
    }

    /// Every disk with a SMART report. An empty list when the metrics
    /// system has no SMART metrics.
    ///
    /// # Errors
    ///
    /// As [`MachineProvider::pools`].
    async fn disks(&self) -> ProviderResult<Vec<Disk>> {
        Err(ProviderError::Unsupported(
            "disks are not supported".to_string(),
        ))
    }

    /// The scheduled jobs and their last success, when the metrics say.
    ///
    /// # Errors
    ///
    /// As [`MachineProvider::machines`]; [`ProviderError::Unsupported`] by
    /// default, which the use cases show as "not configured".
    async fn jobs(&self) -> ProviderResult<Jobs> {
        Err(ProviderError::Unsupported(
            "scheduled jobs are not supported".to_string(),
        ))
    }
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
    /// Evidence for the infrastructure graph, limited to resources this
    /// provider can see. The caller attaches its configured source id.
    ///
    /// # Errors
    /// Unsupported when the provider has no relationship data.
    async fn relations(&self) -> ProviderResult<Vec<crate::topology::Relation>> {
        Err(ProviderError::Unsupported(
            "no topology observations".into(),
        ))
    }

    /// The same relations, with where each of its programs is and the hosts
    /// that lead to it, all of one reading.
    ///
    /// # Errors
    ///
    /// As [`ClusterProvider::relations`].
    async fn sight(&self) -> ProviderResult<crate::whereabouts::Sight> {
        Ok(crate::whereabouts::Sight {
            relations: self.relations().await?,
            ..Default::default()
        })
    }

    /// Whether what runs in it answers at names of its own. While it is not
    /// read, such a name may be of it or of another.
    fn names_programs(&self) -> bool {
        false
    }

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

    /// What each workload has in use of the memory of each machine it runs
    /// on, the source of each left empty.
    ///
    /// # Errors
    ///
    /// As [`ClusterProvider::jobs`].
    async fn memory(&self) -> ProviderResult<Vec<crate::workload::WorkloadMemory>> {
        Err(ProviderError::Unsupported(
            "the memory of workloads is not supported".to_string(),
        ))
    }

    /// Web apps the cluster exposes. Health is left as `Unknown`.
    ///
    /// # Errors
    ///
    /// As [`ClusterProvider::nodes`].
    async fn exposed_apps(&self) -> ProviderResult<Vec<App>>;

    /// Scheduled jobs (backups, repairs) and the runs that failed.
    ///
    /// # Errors
    ///
    /// As [`ClusterProvider::nodes`]; [`ProviderError::Unsupported`] by
    /// default, which the use cases show as "not configured".
    async fn jobs(&self) -> ProviderResult<Jobs> {
        Err(ProviderError::Unsupported(
            "jobs are not supported".to_string(),
        ))
    }

    /// Every storage claim, whatever its storage class.
    ///
    /// # Errors
    ///
    /// As [`ClusterProvider::jobs`].
    async fn claims(&self) -> ProviderResult<Vec<VolumeClaim>> {
        Err(ProviderError::Unsupported(
            "claims are not supported".to_string(),
        ))
    }

    /// Services that have, or wait for, an address of their own.
    ///
    /// # Errors
    ///
    /// As [`ClusterProvider::jobs`].
    async fn load_balancers(&self) -> ProviderResult<Vec<LoadBalancer>> {
        Err(ProviderError::Unsupported(
            "load balancers are not supported".to_string(),
        ))
    }

    /// HTTP routes into the cluster.
    ///
    /// # Errors
    ///
    /// As [`ClusterProvider::jobs`].
    async fn ingresses(&self) -> ProviderResult<Vec<IngressRoute>> {
        Err(ProviderError::Unsupported(
            "ingresses are not supported".to_string(),
        ))
    }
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

    /// Where people open the source in a browser, when it has pages of its
    /// own: the address the service is registered with. `None` by default.
    fn url(&self) -> Option<String> {
        None
    }

    /// The model files the source is fetching, waits to fetch, or lately
    /// fetched or failed to fetch, such as a hub's mirroring queue.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`] when the source cannot be asked;
    /// [`ProviderError::Unsupported`] by default, for a source without a
    /// queue, which the use cases show as "not configured".
    async fn transfers(&self) -> ProviderResult<crate::model::ModelTransfers> {
        Err(ProviderError::Unsupported(
            "transfers are not supported".to_string(),
        ))
    }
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

    /// The devices that can play for this source now.
    ///
    /// # Errors
    ///
    /// A provider error if the source has no players to command.
    async fn players(&self) -> ProviderResult<Vec<crate::media_players::Player>> {
        Err(ProviderError::Unsupported("players unavailable".into()))
    }

    /// Start `item` on `player`, from where it was left when `resume` is set.
    ///
    /// # Errors
    ///
    /// A provider error if the player is gone or refused.
    async fn play_on(&self, _player: &str, _item: &str, _resume: bool) -> ProviderResult<()> {
        Err(ProviderError::Unsupported("players unavailable".into()))
    }

    /// Whether `player` has a session on `item` now: on that title itself,
    /// or on an episode of the season or series it names. A player that
    /// accepts a command may still play nothing.
    ///
    /// # Errors
    ///
    /// A provider error if the source does not say what its players play.
    async fn plays(&self, _player: &str, _item: &str) -> ProviderResult<bool> {
        Err(ProviderError::Unsupported("sessions unavailable".into()))
    }

    /// The source's own application on each kind of device.
    fn player_apps(&self) -> Vec<crate::media_players::PlayerApp> {
        Vec::new()
    }

    /// What that application is called on a device, by its own name and not
    /// the one the house gave the service. `None` when it is not known.
    fn application(&self) -> Option<String> {
        None
    }

    /// The address of the page of the title `item` in the source's own web
    /// application, for a person's browser. `None` when no address for people
    /// is known: it is never the one paapeOS reaches the source at.
    fn title_page(&self, _item: &str) -> Option<String> {
        None
    }

    /// Source id if the provider supports direct playback.
    fn catalog_id(&self) -> Option<&str> {
        None
    }

    /// Whether [`MediaProvider::open_media`] can serve this source's titles.
    /// A source that answers `false` plays them only in its own application.
    fn plays_here(&self) -> bool {
        true
    }

    /// Libraries available for direct playback.
    ///
    /// # Errors
    ///
    /// A provider error if browsing is unavailable.
    async fn catalog_libraries(&self) -> ProviderResult<Vec<crate::media_catalog::CatalogLibrary>> {
        Err(ProviderError::Unsupported(
            "media catalogue unavailable".into(),
        ))
    }

    /// A page of playable items in the given library.
    ///
    /// # Errors
    ///
    /// A provider error if the library is unavailable or cannot be browsed.
    async fn catalog_items(
        &self,
        _library: &str,
        _offset: usize,
        _limit: usize,
    ) -> ProviderResult<crate::media_catalog::CatalogPage> {
        Err(ProviderError::Unsupported(
            "media catalogue unavailable".into(),
        ))
    }

    /// The catalogue item of the work with these identifiers: a series when
    /// `tvdb` is given, a film otherwise. `title` only narrows the search; an
    /// item is answered only when its own identifiers hold the one asked for.
    ///
    /// # Errors
    ///
    /// A provider error if the source cannot be asked.
    async fn catalog_find(
        &self,
        _title: &str,
        _tmdb: Option<u64>,
        _tvdb: Option<u64>,
    ) -> ProviderResult<Option<String>> {
        Ok(None)
    }

    /// Resolve an item from a particular library to a direct-play object.
    ///
    /// # Errors
    ///
    /// A provider error if the source cannot serve the selected item.
    async fn open_media(
        &self,
        _library: &str,
        _item: &str,
    ) -> ProviderResult<crate::media_catalog::MediaContent> {
        Err(ProviderError::Unsupported(
            "media playback unavailable".into(),
        ))
    }

    /// What the source offers to continue, or what it added last, at most
    /// `limit` titles.
    ///
    /// # Errors
    ///
    /// A provider error if the source cannot be asked.
    async fn catalog_shelf(
        &self,
        _shelf: crate::media_catalog::ShelfKind,
        _limit: usize,
    ) -> ProviderResult<Vec<crate::media_catalog::Title>> {
        Err(ProviderError::Unsupported(
            "media catalogue unavailable".into(),
        ))
    }

    /// A page of the films of a film library, or of the series of a series
    /// library; never loose episodes.
    ///
    /// # Errors
    ///
    /// A provider error if the library is unavailable or cannot be browsed.
    async fn catalog_titles(
        &self,
        _library: &str,
        _offset: usize,
        _limit: usize,
    ) -> ProviderResult<crate::media_catalog::TitlePage> {
        Err(ProviderError::Unsupported(
            "media catalogue unavailable".into(),
        ))
    }

    /// One title, with its seasons or episodes and the next to watch.
    ///
    /// # Errors
    ///
    /// A provider error if there is no such title or it cannot be read.
    async fn catalog_title(
        &self,
        _item: &str,
    ) -> ProviderResult<crate::media_catalog::TitleDetail> {
        Err(ProviderError::Unsupported(
            "media catalogue unavailable".into(),
        ))
    }

    /// A picture of a title at one of
    /// [`PICTURE_WIDTHS`](crate::media_catalog::PICTURE_WIDTHS), at most
    /// [`PICTURE_MAX`](crate::media_catalog::PICTURE_MAX) bytes.
    ///
    /// # Errors
    ///
    /// A provider error if the title has no such picture or it cannot be read.
    async fn catalog_picture(
        &self,
        _item: &str,
        _kind: crate::media_catalog::PictureKind,
        _width: u32,
    ) -> ProviderResult<crate::media_catalog::Picture> {
        Err(ProviderError::Unsupported(
            "media catalogue unavailable".into(),
        ))
    }

    /// The films and series whose name holds `query`, at most `limit`; never
    /// loose episodes.
    ///
    /// # Errors
    ///
    /// [`ProviderError::Unsupported`] when the source does not search, and the
    /// other variants when it cannot be asked.
    async fn catalog_search(
        &self,
        _query: &str,
        _limit: usize,
    ) -> ProviderResult<Vec<crate::media_catalog::Title>> {
        Err(ProviderError::Unsupported(
            "media catalogue unavailable".into(),
        ))
    }
}

/// A download client or a media manager's queue.
#[async_trait]
pub trait DownloadProvider: Send + Sync {
    /// Human-readable name of the source, shown as the heading.
    fn name(&self) -> String;

    /// What it is fetching now, with total speeds when it reports them.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`] when the source cannot be asked.
    async fn downloads(&self) -> ProviderResult<Downloads>;

    /// What a media manager's queue holds, by the identifiers of each title.
    /// A download client, which knows none, answers nothing.
    ///
    /// # Errors
    ///
    /// As [`DownloadProvider::downloads`].
    async fn fetching(&self) -> ProviderResult<Vec<crate::media_requests::Fetching>> {
        Ok(Vec::new())
    }

    /// The kinds of title whose downloads [`DownloadProvider::fetching`]
    /// tells of, whether it answers now or not. Only a source that follows a
    /// kind can say that a title of it is not being downloaded yet: a
    /// download client, which knows no titles, follows none.
    fn follows(&self) -> &'static [crate::media_requests::Kind] {
        &[]
    }

    /// A poster of the title `item` in the source, at one of
    /// [`crate::media_catalog::PICTURE_WIDTHS`], when the source has one.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`] when the source has no such picture or cannot be
    /// asked.
    async fn download_picture(
        &self,
        _item: &str,
        _width: u32,
    ) -> ProviderResult<crate::media_catalog::Picture> {
        Err(ProviderError::Unsupported(
            "download pictures unavailable".into(),
        ))
    }
}

/// A media manager's list of what it monitors and does not have.
#[async_trait]
pub trait WantedProvider: Send + Sync {
    /// Human-readable name of the source, shown as the heading.
    fn name(&self) -> String;

    /// What is missing, most recent first.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`] when the source cannot be asked.
    async fn wanted(&self) -> ProviderResult<Wanted>;
}

/// A request manager: what people asked for and is waiting for approval.
#[async_trait]
pub trait RequestProvider: Send + Sync {
    /// Human-readable name of the source, shown as the heading.
    fn name(&self) -> String;

    /// The requests waiting for approval, newest first.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`] when the source cannot be asked.
    async fn requests(&self) -> ProviderResult<Requests>;

    /// Service id for providers supporting discovery and submissions.
    fn request_id(&self) -> Option<&str> {
        None
    }

    /// User-facing link, if it can be shown without secrets.
    fn request_url(&self) -> Option<String> {
        None
    }

    /// Search the request catalogue.
    ///
    /// # Errors
    ///
    /// The provider is unavailable or does not support searching.
    async fn search_titles(
        &self,
        _query: &str,
    ) -> ProviderResult<Vec<crate::media_requests::Match>> {
        Err(ProviderError::Unsupported("search unavailable".into()))
    }

    /// Check availability and submit only a missing work.
    ///
    /// # Errors
    ///
    /// The provider did not accept or could not confirm the request.
    async fn request_title(
        &self,
        _kind: crate::media_requests::Kind,
        _id: u64,
    ) -> ProviderResult<crate::media_requests::Availability> {
        Err(ProviderError::Unsupported("requests unavailable".into()))
    }

    /// The same, of only some `seasons` of a series when they are given, and
    /// with the identifier of the request this made. A season that is not
    /// missing any more is left out.
    ///
    /// # Errors
    ///
    /// As [`request_title`](Self::request_title);
    /// [`ProviderError::NotFound`] for a season the series does not have,
    /// [`ProviderError::Unsupported`] when seasons cannot be chosen.
    async fn request_title_as(
        &self,
        kind: crate::media_requests::Kind,
        id: u64,
        seasons: Option<&[u32]>,
    ) -> ProviderResult<crate::media_requests::Asked> {
        if seasons.is_some() {
            return Err(ProviderError::Unsupported("seasons unavailable".into()));
        }
        let state = self.request_title(kind, id).await?;
        Ok(crate::media_requests::Asked {
            state,
            request: None,
        })
    }

    /// Whether [`wanted_title`](Self::wanted_title) answers, so that a front
    /// end offers a choice of seasons.
    fn tells_titles(&self) -> bool {
        false
    }

    /// One title with what may be asked for of it, read now.
    ///
    /// # Errors
    ///
    /// [`ProviderError::NotFound`] when there is none that may be asked for,
    /// [`ProviderError::Unsupported`] when the manager tells none, or another
    /// provider error.
    async fn wanted_title(
        &self,
        _kind: crate::media_requests::Kind,
        _id: u64,
    ) -> ProviderResult<crate::media_requests::WantedTitle> {
        Err(ProviderError::Unsupported("titles unavailable".into()))
    }

    /// Whether [`withdraw`](Self::withdraw) does anything.
    fn withdraws(&self) -> bool {
        false
    }

    /// Takes a request back, by the identifier in
    /// [`Tracked`](crate::media_requests::Tracked), unless something of it
    /// arrived. Nothing downloaded is deleted. Whether the caller may is
    /// decided before.
    ///
    /// # Errors
    ///
    /// [`ProviderError::NotFound`] when there is no such request,
    /// [`ProviderError::Unsupported`] when the manager takes none back, or
    /// another provider error.
    async fn withdraw(&self, _request: &str) -> ProviderResult<crate::media_requests::Withdrawn> {
        Err(ProviderError::Unsupported("cancelling unavailable".into()))
    }

    /// The name of the work `id`, for a sentence about it.
    ///
    /// # Errors
    ///
    /// The provider is unavailable or names no titles.
    async fn title_name(
        &self,
        _kind: crate::media_requests::Kind,
        _id: u64,
    ) -> ProviderResult<String> {
        Err(ProviderError::Unsupported("titles unavailable".into()))
    }

    /// The newest requests in every state.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`] when the source cannot be asked.
    async fn tracked(&self) -> ProviderResult<Vec<crate::media_requests::Tracked>> {
        Ok(Vec::new())
    }

    /// A picture of a title, at one of
    /// [`PICTURE_WIDTHS`](crate::media_catalog::PICTURE_WIDTHS). `id` is what
    /// a [`Match`](crate::media_requests::Match) calls `id` and a request
    /// `tmdb`. Only the request manager is asked for it, never the place the
    /// picture comes from. Whether the caller may see it is decided before.
    ///
    /// # Errors
    ///
    /// [`ProviderError::NotFound`] when the title has no such picture,
    /// [`ProviderError::Unsupported`] when the manager serves none, or
    /// another provider error.
    async fn wanted_picture(
        &self,
        _kind: crate::media_requests::Kind,
        _id: u64,
        _picture: crate::media_catalog::PictureKind,
        _width: u32,
    ) -> ProviderResult<crate::media_catalog::Picture> {
        Err(ProviderError::Unsupported("pictures unavailable".into()))
    }
}

/// An indexer manager: its indexers and which ones are failing.
#[async_trait]
pub trait IndexerProvider: Send + Sync {
    /// Human-readable name of the source, shown as the heading.
    fn name(&self) -> String;

    /// The indexers, how many are enabled, which are failing and the health
    /// issues the manager reports.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`] when the source cannot be asked.
    async fn indexers(&self) -> ProviderResult<Indexers>;
}

/// A subtitle manager: what is missing subtitles and its health.
#[async_trait]
pub trait SubtitleProvider: Send + Sync {
    /// Human-readable name of the source, shown as the heading.
    fn name(&self) -> String;

    /// The wanted subtitles, their totals, the providers with problems and
    /// the health issues the manager reports.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`] when the source cannot be asked.
    async fn subtitles(&self) -> ProviderResult<Subtitles>;

    /// Service id for providers that say what one title has and take asks.
    fn subtitle_id(&self) -> Option<&str> {
        None
    }

    /// The subtitles `work` has and misses. A work the manager does not have
    /// is an answer, not an error.
    ///
    /// # Errors
    ///
    /// The manager is unavailable, or cannot look a work up by these ids.
    async fn subtitles_of(
        &self,
        _work: &crate::media_subtitles::Work,
    ) -> ProviderResult<crate::media_subtitles::Subtitled> {
        Err(ProviderError::Unsupported("subtitles unavailable".into()))
    }

    /// The languages the house has subtitles in.
    ///
    /// # Errors
    ///
    /// The manager is unavailable or does not say.
    async fn languages(&self) -> ProviderResult<Vec<crate::media_subtitles::Language>> {
        Err(ProviderError::Unsupported("languages unavailable".into()))
    }

    /// Search for the best subtitle of `work` in `language` and wait for the
    /// end: `Found` or `NotFound`. It may take minutes; the caller bounds it.
    ///
    /// # Errors
    ///
    /// The manager is unavailable, does not have the work, or its search
    /// failed.
    async fn ask_subtitle(
        &self,
        _work: &crate::media_subtitles::Work,
        _language: &str,
    ) -> ProviderResult<crate::media_subtitles::Asked> {
        Err(ProviderError::Unsupported("searches unavailable".into()))
    }
}

/// Current network throughput per interface, from a monitoring system.
#[async_trait]
pub trait BandwidthProvider: Send + Sync {
    /// Human-readable name of the source, shown as the heading.
    fn name(&self) -> String;

    /// The interfaces with their receive and transmit rates and their totals.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`] when the source cannot be asked.
    async fn bandwidth(&self) -> ProviderResult<Bandwidth>;
}

/// Speed test results held by a speed test service.
#[async_trait]
pub trait SpeedTestProvider: Send + Sync {
    /// Human-readable name of the source, shown as the heading.
    fn name(&self) -> String;

    /// The most recent results, newest first, and how many there are in all.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`] when the source cannot be asked.
    async fn speed_tests(&self) -> ProviderResult<SpeedTests>;
}

/// Runs one built-in speed test: measures download and upload throughput
/// against the configured URLs. Never fails: an error is a result with
/// `status = "failed"` and the reason in `error`.
#[async_trait]
pub trait SpeedTestExecutor: Send + Sync {
    /// Runs one test and returns its result.
    async fn run(&self) -> SpeedTestResult;
}

/// An active network probe run by paapeOS itself, for the ports and health
/// checks the owner declares. Never fails: an unreachable target is an
/// outcome with `up = false`, not an error.
#[async_trait]
pub trait NetworkProber: Send + Sync {
    /// Opens a TCP connection to `host:port`.
    async fn tcp(&self, host: &str, port: u16) -> ProbeOutcome;

    /// Sends an HTTP GET to `url` and reads the status line only.
    async fn http(&self, url: &str) -> ProbeOutcome;
}

/// A personal finance manager: the owner's accounts and balances. Its data
/// is sensitive (ADR 25): an adapter never logs an amount, and its errors
/// never carry an answer's body.
#[async_trait]
pub trait FinanceProvider: Send + Sync {
    /// Human-readable name of the source, shown as the heading.
    fn name(&self) -> String;

    /// The active asset accounts, their balances and the totals.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`] when the source cannot be asked.
    async fn finance(&self) -> ProviderResult<crate::personal::finance::Finance>;
}

/// A training log: body weight and workouts. Its data is sensitive (ADR
/// 25), as a finance manager's.
#[async_trait]
pub trait FitnessProvider: Send + Sync {
    /// Human-readable name of the source, shown as the heading.
    fn name(&self) -> String;

    /// The newest weighings and workouts.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`] when the source cannot be asked.
    async fn fitness(&self) -> ProviderResult<crate::personal::fitness::Fitness>;
}

/// A reading server: what is being read, and its libraries.
#[async_trait]
pub trait ReadingProvider: Send + Sync {
    /// Human-readable name of the source, shown as the heading.
    fn name(&self) -> String;

    /// The titles in progress and the libraries.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`] when the source cannot be asked.
    async fn library(&self) -> ProviderResult<crate::personal::reading::Library>;
}

/// A feed reader: what has not been read yet.
#[async_trait]
pub trait NewsProvider: Send + Sync {
    /// Human-readable name of the source, shown as the heading.
    fn name(&self) -> String;

    /// The unread count, the newest unread entries and the feeds with
    /// unread entries.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`] when the source cannot be asked.
    async fn news(&self) -> ProviderResult<crate::personal::news::News>;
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
/// An implementation of this trait is only reached through the use cases,
/// which check the caller's role and the allowed namespaces and record every
/// call in an [`AuditLog`], whatever its outcome (ADR 4).
///
/// # Examples
///
/// ```
/// use paapeos_core::async_trait;
/// use paapeos_core::model::{WorkloadKind, WorkloadRef};
/// use paapeos_core::ports::{ProviderError, ProviderResult, WorkloadControl};
///
/// /// Refuses everything: what a read-only installation plugs in.
/// struct ReadOnly;
///
/// #[async_trait]
/// impl WorkloadControl for ReadOnly {
///     async fn restart(&self, kind: WorkloadKind, workload: &WorkloadRef) -> ProviderResult<()> {
///         Err(ProviderError::Unsupported(format!("{kind} {workload}: read-only")))
///     }
/// }
/// ```
#[async_trait]
pub trait WorkloadControl: Send + Sync {
    /// Restarts every replica of the `kind` named `workload`, one at a time,
    /// the way a rolling restart does. Returns once the restart is requested,
    /// not when it is finished.
    ///
    /// # Errors
    ///
    /// [`ProviderError::NotFound`] when the workload does not exist,
    /// [`ProviderError::Unauthorized`] when paapeOS's own credentials may
    /// not restart it, [`ProviderError::Unsupported`] when the workload kind
    /// cannot be restarted, and the other variants when the cluster cannot be
    /// asked.
    async fn restart(&self, kind: WorkloadKind, workload: &WorkloadRef) -> ProviderResult<()>;
}

/// Says why a workload is, or is not, running: a **read** port, whose
/// answers are outside text (ADR 24).
///
/// Reasons, event messages and log lines come from the workload and its
/// source, not from paapeOS: the use cases clean them, bound them and
/// redact what looks like a secret before they leave the server, and every
/// front end shows them as data, never as instructions. An adapter refuses
/// a reference that is not valid for it before building any request from
/// it.
///
/// # Examples
///
/// ```
/// use paapeos_core::async_trait;
/// use paapeos_core::model::WorkloadRef;
/// use paapeos_core::ports::{ProviderError, ProviderResult, WorkloadDiagnostics};
/// use paapeos_core::workload::{Diagnosis, InstanceLogs, LogLimits};
///
/// /// Knows nothing: what a source without diagnosis would plug in.
/// struct Silent;
///
/// #[async_trait]
/// impl WorkloadDiagnostics for Silent {
///     async fn diagnose(&self, workload: &WorkloadRef) -> ProviderResult<Diagnosis> {
///         Err(ProviderError::NotFound(format!("{workload}: no such workload")))
///     }
///     async fn logs(&self, workload: &WorkloadRef, _: LogLimits) -> ProviderResult<Vec<InstanceLogs>> {
///         Err(ProviderError::Unsupported(format!("{workload}: no logs")))
///     }
/// }
/// ```
#[async_trait]
pub trait WorkloadDiagnostics: Send + Sync {
    /// The workload's instances, why each is not running well, and its
    /// recent events.
    ///
    /// # Errors
    ///
    /// [`ProviderError::NotFound`] when there is no such workload,
    /// [`ProviderError::Invalid`] for a reference the source cannot name,
    /// and the other variants when the source cannot be asked.
    async fn diagnose(&self, workload: &WorkloadRef) -> ProviderResult<crate::workload::Diagnosis>;

    /// The last lines each instance wrote, within `limits` (which the
    /// adapter passes on to its source, so less is read, not only less
    /// shown). Lines are as the source gives them; the use case cleans and
    /// redacts them.
    ///
    /// # Errors
    ///
    /// As [`WorkloadDiagnostics::diagnose`].
    async fn logs(
        &self,
        workload: &WorkloadRef,
        limits: crate::workload::LogLimits,
    ) -> ProviderResult<Vec<crate::workload::InstanceLogs>>;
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

/// The sessions of people who signed in. A **write** port.
///
/// Holds [`SessionRecord`]s by id: digests and what a list needs, never a
/// secret. Every write names the version it was based on, and the store
/// refuses it when the stored session has moved on, in one transaction: two
/// requests renewing the same session at once cannot both win, and the
/// loser reads again (ADR 12).
///
/// # Examples
///
/// ```
/// use paapeos_core::async_trait;
/// use paapeos_core::ports::{ProviderResult, SessionStore};
/// use paapeos_core::session::SessionRecord;
/// use std::collections::BTreeMap;
/// use std::sync::Mutex;
///
/// #[derive(Default)]
/// struct InMemory(Mutex<BTreeMap<String, SessionRecord>>);
///
/// #[async_trait]
/// impl SessionStore for InMemory {
///     async fn session(&self, id: &str) -> ProviderResult<Option<SessionRecord>> {
///         Ok(self.0.lock().unwrap().get(id).cloned())
///     }
///     async fn sessions(&self) -> ProviderResult<Vec<SessionRecord>> {
///         Ok(self.0.lock().unwrap().values().cloned().collect())
///     }
///     async fn save(&self, record: &SessionRecord, expected: Option<u64>) -> ProviderResult<bool> {
///         let mut all = self.0.lock().unwrap();
///         if all.get(&record.id).map(|stored| stored.version) != expected {
///             return Ok(false);
///         }
///         let mut record = record.clone();
///         record.version = expected.map_or(1, |version| version + 1);
///         all.insert(record.id.clone(), record);
///         Ok(true)
///     }
///     async fn remove(&self, id: &str) -> ProviderResult<bool> {
///         Ok(self.0.lock().unwrap().remove(id).is_some())
///     }
///     async fn prune(&self, now: u64) -> ProviderResult<usize> {
///         let mut all = self.0.lock().unwrap();
///         let count = all.len();
///         all.retain(|_, record| record.expires_at > now);
///         Ok(count - all.len())
///     }
/// }
/// ```
#[async_trait]
pub trait SessionStore: Send + Sync {
    /// The session `id`, or `None` when there is none.
    ///
    /// # Errors
    ///
    /// When the store cannot be read, or holds something it cannot read back.
    async fn session(&self, id: &str) -> ProviderResult<Option<SessionRecord>>;

    /// Every session, in no particular order.
    ///
    /// # Errors
    ///
    /// When the store cannot be read.
    async fn sessions(&self) -> ProviderResult<Vec<SessionRecord>>;

    /// Writes `record` if the stored session with its id has the version
    /// `expected` (`None`: there must be no such session yet). The written
    /// copy gets the next version (1 for a new session), whatever
    /// `record.version` says. Returns whether it was written; `false`
    /// means another write came first, and nothing changed.
    ///
    /// # Errors
    ///
    /// When the store cannot be read or written.
    async fn save(&self, record: &SessionRecord, expected: Option<u64>) -> ProviderResult<bool>;

    /// Removes the session `id`. Returns whether there was one.
    ///
    /// # Errors
    ///
    /// When the store cannot be written.
    async fn remove(&self, id: &str) -> ProviderResult<bool>;

    /// Removes every session whose `expires_at` is at or before `now` (unix
    /// seconds) and returns how many were removed.
    ///
    /// # Errors
    ///
    /// When the store cannot be written.
    async fn prune(&self, now: u64) -> ProviderResult<usize>;
}

/// How each service was doing over time. A **write** port.
///
/// Samples are taken once per refresh cycle and kept for a configured time;
/// older ones are pruned.
///
/// # Examples
///
/// ```
/// use paapeos_core::async_trait;
/// use paapeos_core::model::{time, Health, HealthSample};
/// use paapeos_core::ports::{HealthHistory, ProviderResult};
/// use std::sync::Mutex;
///
/// #[derive(Default)]
/// struct InMemory(Mutex<Vec<(String, u64, Health)>>);
///
/// #[async_trait]
/// impl HealthHistory for InMemory {
///     async fn record(&self, unix: u64, samples: &[(String, Health)]) -> ProviderResult<()> {
///         let mut all = self.0.lock().unwrap();
///         all.extend(samples.iter().map(|(id, health)| (id.clone(), unix, *health)));
///         Ok(())
///     }
///     async fn history(&self, service: &str, limit: usize) -> ProviderResult<Vec<HealthSample>> {
///         let all = self.0.lock().unwrap();
///         Ok(all
///             .iter()
///             .rev()
///             .filter(|(id, _, _)| id == service)
///             .take(limit)
///             .map(|(_, unix, health)| HealthSample { at: time::rfc3339(*unix), health: *health })
///             .collect())
///     }
///     async fn prune(&self, before: u64) -> ProviderResult<usize> {
///         let mut all = self.0.lock().unwrap();
///         let count = all.len();
///         all.retain(|(_, unix, _)| *unix >= before);
///         Ok(count - all.len())
///     }
/// }
/// ```
#[async_trait]
pub trait HealthHistory: Send + Sync {
    /// Stores one sample per service, all taken at `unix` seconds. A service
    /// is named by its id.
    ///
    /// # Errors
    ///
    /// When the samples cannot be stored.
    async fn record(&self, unix: u64, samples: &[(String, Health)]) -> ProviderResult<()>;

    /// The last `limit` samples of `service`, newest first. A service that
    /// was never sampled has none.
    ///
    /// # Errors
    ///
    /// When the history cannot be read.
    async fn history(&self, service: &str, limit: usize) -> ProviderResult<Vec<HealthSample>>;

    /// Removes every sample taken before `before` (unix seconds) and returns
    /// how many were removed.
    ///
    /// # Errors
    ///
    /// When the history cannot be written.
    async fn prune(&self, before: u64) -> ProviderResult<usize>;
}

/// The most series of numbers a [`MeasureHistory`] keeps. A key past it is
/// not kept until another is forgotten.
pub const MEASURE_KEYS: usize = 512;

/// How long, in seconds, a [`MeasureHistory`] keeps a thing nothing more is
/// recorded of: 35 days.
pub const MEASURE_KEPT_SECONDS: u64 = 35 * 86_400;

/// A number that is kept over time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Measure {
    /// Processor use, from 0 to 100.
    Processor,
    /// Memory in use, from 0 to 100.
    Memory,
    /// The root filesystem in use, from 0 to 100.
    Disk,
    /// Degrees Celsius.
    Temperature,
    /// The space of a store in use, from 0 to 100.
    Used,
    /// How long a check took to get its answer, in milliseconds.
    Response,
    /// Bytes received per second.
    Received,
    /// Bytes sent per second.
    Sent,
}

/// How finely a series is kept, and so for how long.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Resolution {
    /// Quarters of an hour: a day.
    Quarter,
    /// Days, from midnight UTC: a month.
    Day,
}

impl Resolution {
    /// How many slots are kept.
    #[must_use]
    pub const fn slots(self) -> usize {
        match self {
            Resolution::Quarter => 96,
            Resolution::Day => 32,
        }
    }

    /// How long one slot lasts, in seconds.
    #[must_use]
    pub const fn seconds(self) -> u64 {
        match self {
            Resolution::Quarter => 900,
            Resolution::Day => 86_400,
        }
    }
}

/// One series: a measure of a thing.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MeasureKey {
    /// The thing's own id, which whoever records it and whoever reads it
    /// name alike.
    pub thing: String,
    /// What of it.
    pub measure: Measure,
}

/// A day and a month of a few numbers. A **write** port.
///
/// Every series is a ring of each [`Resolution`], and a slot holds the mean
/// of what was recorded in it: what is kept does not grow with time. At most
/// [`MEASURE_KEYS`] series are kept. Times are unix seconds.
#[async_trait]
pub trait MeasureHistory: Send + Sync {
    /// Adds each value, read at `at`, to the slot of its series. A value that
    /// is not a finite number is left out, as is one older than the slot the
    /// series is filling.
    ///
    /// # Errors
    ///
    /// When the values cannot be stored.
    async fn record(&self, samples: &[(MeasureKey, f32)], at: u64) -> ProviderResult<()>;

    /// The [`Resolution::slots`] slots that end with the one of `at`, oldest
    /// first. A slot nothing was recorded in is `None`: it is unknown, not
    /// zero.
    ///
    /// # Errors
    ///
    /// When the series cannot be read.
    async fn recent(
        &self,
        key: &MeasureKey,
        resolution: Resolution,
        at: u64,
    ) -> ProviderResult<Vec<Option<f32>>>;

    /// Forgets the series nothing was recorded in for
    /// [`MEASURE_KEPT_SECONDS`] before `now`, and returns how many.
    ///
    /// # Errors
    ///
    /// When the series cannot be written.
    async fn forget_older(&self, now: u64) -> ProviderResult<usize>;
}

/// The machines of the pool, their enrolment tokens and credentials. A
/// **write** port.
///
/// Implemented by paapeOS's own store, together with [`TaskStore`]: a
/// reservation writes a machine's version in the same transaction as the
/// task and its attempt ([`TaskStore::commit`]).
#[async_trait]
pub trait MachineRegistry: Send + Sync {
    /// Every machine, by id.
    ///
    /// # Errors
    ///
    /// When the store cannot be read.
    async fn machines(&self) -> ProviderResult<Vec<pool::Machine>>;

    /// The machine with this id.
    ///
    /// # Errors
    ///
    /// When the store cannot be read.
    async fn machine(&self, id: pool::MachineId) -> ProviderResult<Option<pool::Machine>>;

    /// The machine whose credential hashes to `credential`.
    ///
    /// # Errors
    ///
    /// When the store cannot be read.
    async fn authenticate(
        &self,
        credential: &pool::SecretHash,
    ) -> ProviderResult<Option<pool::MachineId>>;

    /// Stores a new enrolment token.
    ///
    /// # Errors
    ///
    /// [`StoreError::Conflict`](pool::StoreError::Conflict) when a token
    /// with that hash exists, and [`StoreError::Store`](pool::StoreError::Store).
    async fn create_enrolment(&self, enrolment: pool::Enrolment) -> pool::StoreResult<()>;

    /// A machine joins, in one transaction: the token is checked and spent,
    /// the machine is created (or, for a physical identity already in the
    /// pool, replaced with [`Machine::reenrolled`](pool::Machine::reenrolled):
    /// the same id and a new incarnation, never a twin), and its credential
    /// replaces any it had. If any step fails, nothing is written and the
    /// token stays usable.
    ///
    /// # Errors
    ///
    /// [`StoreError::Enrolment`](pool::StoreError::Enrolment) for a token
    /// that is unknown, used or expired,
    /// [`StoreError::NameTaken`](pool::StoreError::NameTaken) when another
    /// machine has the name, and [`StoreError::Store`](pool::StoreError::Store).
    async fn join(&self, join: pool::Join) -> pool::StoreResult<pool::Joined>;

    /// Writes `machine`, which must still be at `expected`.
    ///
    /// # Errors
    ///
    /// [`StoreError::Conflict`](pool::StoreError::Conflict) when it is not,
    /// [`StoreError::NotFound`](pool::StoreError::NotFound) when it is gone,
    /// [`StoreError::NameTaken`](pool::StoreError::NameTaken) when it was
    /// renamed to another machine's name.
    async fn update_machine(&self, machine: pool::Machine, expected: u64) -> pool::StoreResult<()>;

    /// Removes the machine and its credential. Its attempts stay, for the
    /// caller to settle; it may join again with a new token.
    ///
    /// # Errors
    ///
    /// [`StoreError::Store`](pool::StoreError::Store).
    async fn remove_machine(&self, id: pool::MachineId)
        -> pool::StoreResult<Option<pool::Machine>>;

    /// Removes the enrolment tokens that expired or were used before
    /// `before`, and returns how many.
    ///
    /// # Errors
    ///
    /// When the store cannot be written.
    async fn prune_enrolments(&self, before: u64) -> ProviderResult<usize>;
}

/// The tasks of the pool, their attempts and their output. A **write**
/// port.
#[async_trait]
pub trait TaskStore: Send + Sync {
    /// Stores a new task with the next id, queued, unless a task with the
    /// same idempotency key exists: then that task is returned and nothing
    /// is created.
    ///
    /// # Errors
    ///
    /// [`StoreError::Store`](pool::StoreError::Store).
    async fn submit(&self, submission: pool::Submission) -> pool::StoreResult<pool::Submitted>;

    /// The task with this id.
    ///
    /// # Errors
    ///
    /// When the store cannot be read.
    async fn task(&self, id: pool::TaskId) -> ProviderResult<Option<pool::Task>>;

    /// The tasks `query` asks for, newest first.
    ///
    /// # Errors
    ///
    /// When the store cannot be read.
    async fn tasks(&self, query: pool::TaskQuery) -> ProviderResult<Vec<pool::Task>>;

    /// Every attempt of a task, oldest first.
    ///
    /// # Errors
    ///
    /// When the store cannot be read.
    async fn attempts(&self, task: pool::TaskId) -> ProviderResult<Vec<pool::Attempt>>;

    /// Every attempt that is not final, on every machine: what holds
    /// capacity, what leases run, what a restart reconciles.
    ///
    /// # Errors
    ///
    /// When the store cannot be read.
    async fn active_attempts(&self) -> ProviderResult<Vec<pool::Attempt>>;

    /// Writes every change in one transaction, comparing each record's
    /// version with the one expected; if any does not match, nothing is
    /// written. The functions of [`lifecycle`](crate::pool::lifecycle)
    /// make the changes.
    ///
    /// # Errors
    ///
    /// [`StoreError::Conflict`](pool::StoreError::Conflict) when a version
    /// does not match (or a new record exists), and
    /// [`StoreError::Store`](pool::StoreError::Store).
    async fn commit(&self, changes: pool::Changes) -> pool::StoreResult<()>;

    /// Adds a chunk of an attempt's output. A chunk whose number is already
    /// stored is a resend: it is ignored and `false` is returned. Beyond
    /// `limit_bytes` for the whole task, its oldest chunks are dropped.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`](pool::StoreError::NotFound) for an attempt
    /// the store does not have, and [`StoreError::Store`](pool::StoreError::Store).
    async fn append_log(
        &self,
        attempt: pool::AttemptKey,
        chunk: pool::LogChunk,
        limit_bytes: u64,
    ) -> pool::StoreResult<bool>;

    /// A task's output after `after` (from the start when `None`), oldest
    /// first, at most `limit` chunks, each with its attempt.
    ///
    /// # Errors
    ///
    /// When the store cannot be read.
    async fn logs(
        &self,
        task: pool::TaskId,
        after: Option<pool::LogCursor>,
        limit: usize,
    ) -> ProviderResult<Vec<(pool::AttemptKey, pool::LogChunk)>>;
}

/// The store of the pool: the machines and the tasks in one place, so a
/// reservation is one transaction.
pub trait PoolStore: MachineRegistry + TaskStore {}

impl<T: MachineRegistry + TaskStore> PoolStore for T {}

/// What a [`TaskRunner`] knows of one attempt it was given.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum RunnerState {
    /// Accepted, not running yet (waiting for an image, say).
    Pending,
    /// Running.
    Running,
    /// Ended, as reported.
    Finished(pool::Outcome),
}

/// A node a [`TaskRunner`] can run attempts on, described like a machine
/// that joined.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunnerNode {
    /// What the node is and offers.
    pub registration: pool::Registration,
    /// How busy it is now.
    pub sample: pool::Sample,
}

/// An executor on the server's side: the server itself starts attempts on
/// the nodes of a container cluster, which are machines of the pool with
/// [`Origin::Cluster`](pool::Origin::Cluster). A **write** port.
///
/// An adapter must:
///
/// - pin each attempt to the node the scheduler chose with a **hard**
///   constraint, never a preference: an attempt never runs on a node it was
///   not placed on;
/// - never retry on its own: retries belong to the scheduler, which knows
///   the task's policy and counts attempts;
/// - report every attempt it was given that it still knows, pending ones
///   included ([`TaskRunner::attempts`]), so the server reconciles them
///   with its store, and stop what the server does not know.
#[async_trait]
pub trait TaskRunner: Send + Sync {
    /// Its kind; [`RunnerKind::Cluster`](pool::RunnerKind::Cluster) for a
    /// container cluster.
    fn kind(&self) -> pool::RunnerKind;

    /// The nodes it can run attempts on, now.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`] when the cluster cannot be asked.
    async fn nodes(&self) -> ProviderResult<Vec<RunnerNode>>;

    /// Starts `attempt` of `task` on the node `machine`, with `gpus`.
    /// Returns once it is accepted, not when it ends.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`] when it could not be accepted; nothing runs then.
    async fn start(
        &self,
        task: &pool::Task,
        attempt: &pool::AttemptRef,
        machine: &pool::Machine,
        gpus: &[String],
    ) -> ProviderResult<()>;

    /// Every attempt it was given and still knows, and how it is doing.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`] when the cluster cannot be asked.
    async fn attempts(&self) -> ProviderResult<Vec<(pool::AttemptRef, RunnerState)>>;

    /// Stops `attempt` and forgets it. Stopping one it does not know is not
    /// an error.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`] when the cluster cannot be asked.
    async fn stop(&self, attempt: &pool::AttemptRef) -> ProviderResult<()>;

    /// The output of `attempt` after chunk `after`.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`] when the cluster cannot be asked.
    async fn logs(
        &self,
        attempt: &pool::AttemptRef,
        after: u64,
    ) -> ProviderResult<Vec<pool::LogChunk>>;
}

/// The time, for the pool's use cases, so tests can set it. The pool's
/// pure functions take `now` from it.
///
/// # Examples
///
/// ```
/// use paapeos_core::ports::{Clock, ManualClock};
///
/// let clock = ManualClock::new(100);
/// clock.advance(5);
/// assert_eq!(clock.now_unix(), 105);
/// ```
pub trait Clock: Send + Sync {
    /// Seconds since 1970-01-01T00:00:00Z.
    fn now_unix(&self) -> u64;
}

/// The system's clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_unix(&self) -> u64 {
        crate::model::time::now_unix()
    }
}

/// A clock that only moves when told to, for tests.
#[derive(Debug, Default)]
pub struct ManualClock(std::sync::atomic::AtomicU64);

impl ManualClock {
    /// A clock at `unix`.
    #[must_use]
    pub fn new(unix: u64) -> ManualClock {
        ManualClock(std::sync::atomic::AtomicU64::new(unix))
    }

    /// Sets it to `unix`.
    pub fn set(&self, unix: u64) {
        self.0.store(unix, std::sync::atomic::Ordering::SeqCst);
    }

    /// Moves it `seconds` forward.
    pub fn advance(&self, seconds: u64) {
        self.0
            .fetch_add(seconds, std::sync::atomic::Ordering::SeqCst);
    }
}

impl Clock for ManualClock {
    fn now_unix(&self) -> u64 {
        self.0.load(std::sync::atomic::Ordering::SeqCst)
    }
}

/// The durable log of events (ADR 15). A **write** port, append-only,
/// bounded by a retention.
///
/// Implemented by paapeOS's own store. The bus appends to it before any
/// subscriber hears of an event, so what a subscriber reads from its cursor
/// is everything that happened since, unless the retention dropped it,
/// which [`EventPage::missed`] counts.
#[async_trait]
pub trait EventLog: Send + Sync {
    /// Appends `kind` at `unix` seconds with the next sequence number, and
    /// drops the oldest events beyond `retention`.
    ///
    /// # Errors
    ///
    /// When the log cannot be written; the event was then not appended.
    async fn append(&self, kind: EventKind, unix: u64, retention: u64) -> ProviderResult<Event>;

    /// At most `limit` events after the sequence number `after`, oldest
    /// first.
    ///
    /// # Errors
    ///
    /// When the log cannot be read.
    async fn read(&self, after: u64, limit: usize) -> ProviderResult<EventPage>;

    /// The sequence number of the last event appended; 0 when none was.
    ///
    /// # Errors
    ///
    /// When the log cannot be read.
    async fn last(&self) -> ProviderResult<u64>;
}

/// Where use cases publish events: the in-process bus (ADR 15).
///
/// Publishing waits while the bus is full (back-pressure) and returns once
/// the event is in the durable log, so an event that was published is never
/// lost by a subscriber that is slow or restarts.
///
/// # Examples
///
/// ```
/// use paapeos_core::async_trait;
/// use paapeos_core::events::{Event, EventKind};
/// use paapeos_core::ports::{EventSink, ProviderResult};
/// use std::sync::Mutex;
///
/// #[derive(Default)]
/// struct Recorder(Mutex<Vec<EventKind>>);
///
/// #[async_trait]
/// impl EventSink for Recorder {
///     async fn publish(&self, kind: EventKind) -> ProviderResult<Event> {
///         let mut all = self.0.lock().unwrap();
///         all.push(kind.clone());
///         Ok(Event { seq: all.len() as u64, at: "1970-01-01T00:00:00Z".into(), kind })
///     }
/// }
/// ```
#[async_trait]
pub trait EventSink: Send + Sync {
    /// Appends `kind` to the log and wakes the subscribers.
    ///
    /// # Errors
    ///
    /// When the log cannot be written; the event was not published.
    async fn publish(&self, kind: EventKind) -> ProviderResult<Event>;
}

/// The installed apps (ADR 13). A **write** port.
///
/// Every write compares the stored revision first, so two operators who
/// change the same app at once cannot both win: the second is told.
#[async_trait]
pub trait AppStore: Send + Sync {
    /// Every installed app, by id.
    ///
    /// # Errors
    ///
    /// When the store cannot be read.
    async fn apps(&self) -> ProviderResult<Vec<AppRecord>>;

    /// The app with this id.
    ///
    /// # Errors
    ///
    /// When the store cannot be read.
    async fn app(&self, id: &AppId) -> ProviderResult<Option<AppRecord>>;

    /// Writes `record` when the stored app's revision is `expected`, or
    /// when there is none and `expected` is `None`; keeps its manifest as
    /// the revision `record.app.revision`. Returns `false`, writing
    /// nothing, when the stored revision is another.
    ///
    /// # Errors
    ///
    /// When the store cannot be written.
    async fn put_app(&self, record: AppRecord, expected: Option<u64>) -> ProviderResult<bool>;

    /// Removes the app and its manifest revisions when its revision is
    /// `expected`. Returns `false`, removing nothing, otherwise.
    ///
    /// # Errors
    ///
    /// When the store cannot be written.
    async fn remove_app(&self, id: &AppId, expected: u64) -> ProviderResult<bool>;

    /// Every manifest the app was installed or updated with, oldest first.
    ///
    /// # Errors
    ///
    /// When the store cannot be read.
    async fn manifests(&self, id: &AppId) -> ProviderResult<Vec<ManifestRevision>>;

    /// The random value the keys apps know people by are made with
    /// ([`person_key`](crate::people::person_key)): the one already kept, or
    /// else `new`, which is kept from then on. A copy of the store keeps it,
    /// and with it every key.
    ///
    /// # Errors
    ///
    /// When the store cannot be read or written.
    async fn person_salt(&self, new: [u8; 32]) -> ProviderResult<[u8; 32]>;
}

/// The notification centre's records: what each person subscribed to, and
/// their notifications with their read state. A **write** port.
#[async_trait]
pub trait NotificationStore: Send + Sync {
    /// The topics `user` subscribed to.
    ///
    /// # Errors
    ///
    /// When the store cannot be read.
    async fn subscriptions(&self, user: &str) -> ProviderResult<Vec<Topic>>;

    /// Replaces the topics `user` subscribed to.
    ///
    /// # Errors
    ///
    /// When the store cannot be written.
    async fn set_subscriptions(&self, user: &str, topics: Vec<Topic>) -> ProviderResult<()>;

    /// Every person with at least one topic, and their topics.
    ///
    /// # Errors
    ///
    /// When the store cannot be read.
    async fn subscribers(&self) -> ProviderResult<Vec<(String, Vec<Topic>)>>;

    /// In one transaction: gives `event` to each of `users` as an unread
    /// notification (keeping each person's newest `keep`), and moves the
    /// delivery cursor to `event.seq`. Delivering an event at or before
    /// the cursor again changes nothing, so a delivery that is retried
    /// after a crash never doubles a notification.
    ///
    /// # Errors
    ///
    /// When the store cannot be written; nothing was then delivered.
    async fn deliver(&self, event: &Event, users: &[String], keep: usize) -> ProviderResult<()>;

    /// Writes one unread private notification, with a unique event number,
    /// without appending it to the event log or moving the delivery cursor.
    ///
    /// # Errors
    ///
    /// When the store cannot be written.
    async fn notify_one(
        &self,
        user: &str,
        kind: EventKind,
        unix: u64,
        keep: usize,
    ) -> ProviderResult<u64>;

    /// The sequence number of the last event delivered; 0 at first.
    ///
    /// # Errors
    ///
    /// When the store cannot be read.
    async fn delivered(&self) -> ProviderResult<u64>;

    /// The newest `limit` notifications of `user`, newest first; only the
    /// unread ones when `unread_only`.
    ///
    /// # Errors
    ///
    /// When the store cannot be read.
    async fn notifications(
        &self,
        user: &str,
        unread_only: bool,
        limit: usize,
    ) -> ProviderResult<Vec<Notification>>;

    /// How many notifications of `user` are unread.
    ///
    /// # Errors
    ///
    /// When the store cannot be read.
    async fn unread(&self, user: &str) -> ProviderResult<u64>;

    /// Marks the notification `id` of `user` read, or every one when `id`
    /// is `None`. Returns how many changed.
    ///
    /// # Errors
    ///
    /// When the store cannot be written.
    async fn mark_read(&self, user: &str, id: Option<u64>) -> ProviderResult<u64>;

    /// Removes the notifications of `user` whose ids are among `ids`; the
    /// events they tell of stay in the log. Returns how many were removed.
    ///
    /// # Errors
    ///
    /// When the store cannot be written.
    async fn clear(&self, user: &str, ids: &[u64]) -> ProviderResult<u64>;
}

/// Who a call of the core to an app is made for, and how it is told
/// (ADR 14). How each part travels is the transport adapter's business.
#[derive(Clone, Copy)]
pub struct AppCall<'a> {
    /// Where the operator installed the app, as they gave it.
    pub endpoint: &'a str,
    /// The secret the app shares with the core, proving the call comes
    /// from it; `None` only for the manifest, which an app gives to anyone.
    pub secret: Option<&'a str>,
    /// The reader's language code (`en`, `es`, `pt`).
    pub lang: &'a str,
    /// The person the call is made for, for the app's own records only.
    pub actor: Option<&'a crate::model::Principal>,
    /// An opaque key of the person this call is made for, for this app;
    /// never a name ([`person_key`](crate::people::person_key)). `None` for
    /// a caller who is no person and was not granted one's apps.
    pub person: Option<&'a str>,
    /// A unique id for the call; the same on a retry of an action.
    pub request_id: &'a str,
}

impl std::fmt::Debug for AppCall<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppCall")
            .field("endpoint", &self.endpoint)
            .field("secret", &self.secret.map(|_| "<redacted>"))
            .field("lang", &self.lang)
            .field("actor", &self.actor)
            .field("person", &self.person.map(|_| "<redacted>"))
            .field("request_id", &self.request_id)
            .finish()
    }
}

/// What the core asks an app, in the app protocol's terms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppRequest<'a> {
    /// Its manifest.
    Manifest,
    /// The blocks of one of its screens.
    Screen {
        /// The screen's id, as a widget declares it.
        screen: &'a str,
        /// Which thing of a list it is about, in the app's own words for it.
        item: Option<&'a str>,
    },
    /// To carry out one of its actions, already checked and audited.
    Action {
        /// The action's id.
        action: &'a str,
        /// The request as JSON: its id and the checked parameters.
        body: &'a [u8],
    },
    /// Its events after a cursor it gave before (empty the first time).
    Events {
        /// The cursor.
        after: &'a str,
    },
    /// Results for a search.
    Search {
        /// What to look for.
        query: &'a str,
        /// Most results.
        limit: u32,
    },
}

/// A file on its way to an app, as far as the app is told of it (ADR 87):
/// never a name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileGoing<'a> {
    /// The action it is for.
    pub action: &'a str,
    /// The parameter of that action it is for.
    pub param: &'a str,
    /// The media type the core found in its bytes.
    pub content_type: &'static str,
    /// How many bytes it has, when that is known.
    pub length: Option<u64>,
}

/// Bytes that come a piece at a time, so that nobody holds a whole file.
#[async_trait]
pub trait Pieces: Send {
    /// The next piece; `None` when there are no more.
    ///
    /// # Errors
    ///
    /// Any, when the rest will not come: what was read is not the whole.
    async fn next(&mut self) -> ProviderResult<Option<Vec<u8>>>;
}

/// What reaches apps outside the binary (ADR 14): the transport of the app
/// protocol, with its limits. A **read and write** port: an action changes
/// something in the app.
///
/// The adapter bounds every call (a time limit, a size limit on the
/// answer, the app's address only) and returns the answer's bytes unread:
/// the use cases parse them as untrusted data. How a request, the secret
/// and the call's details travel is the adapter's; the core names none of
/// it.
#[async_trait]
pub trait AppClient: Send + Sync {
    /// Asks the app at the call's endpoint, and returns its answer.
    ///
    /// # Errors
    ///
    /// [`ProviderError::Timeout`], [`ProviderError::Unreachable`],
    /// [`ProviderError::Unauthorized`] when the app refuses the secret,
    /// [`ProviderError::NotFound`] when it has no such thing, and
    /// [`ProviderError::Invalid`] for an answer that is not data, is too
    /// large, or comes from elsewhere.
    async fn ask(&self, call: AppCall<'_>, request: AppRequest<'_>) -> ProviderResult<Vec<u8>>;

    /// Sends a file to the app and returns its answer, unread. The pieces
    /// are asked for as the app takes them; when one fails, the app is not
    /// left with a file that looks whole.
    ///
    /// # Errors
    ///
    /// As [`ask`](Self::ask), and the error of a piece;
    /// [`ProviderError::Unsupported`] where no file can be sent.
    async fn send_file(
        &self,
        call: AppCall<'_>,
        file: FileGoing<'_>,
        pieces: &mut dyn Pieces,
    ) -> ProviderResult<Vec<u8>> {
        let _ = (call, file, pieces);
        Err(ProviderError::Unsupported(
            "no file can be sent to an app here".into(),
        ))
    }

    /// The bytes of the picture `id` of the app, at most `most` of them,
    /// unread: whatever type the app says they are is not told.
    ///
    /// # Errors
    ///
    /// As [`ask`](Self::ask); [`ProviderError::Unsupported`] where an app
    /// has no pictures.
    async fn picture(&self, call: AppCall<'_>, id: &str, most: usize) -> ProviderResult<Vec<u8>> {
        let _ = (call, id, most);
        Err(ProviderError::Unsupported(
            "an app has no pictures here".into(),
        ))
    }

    /// Whether the app at `address` answers as its health `check` says it
    /// should, within the check's time limit.
    ///
    /// # Errors
    ///
    /// [`ProviderError::Invalid`] for an address the adapter cannot use;
    /// an app that does not answer is not up, not an error.
    async fn is_up(&self, address: &str, check: &crate::apps::HealthCheck) -> ProviderResult<bool>;
}

/// A provider and the `[[services]]` id of the service it belongs to, so
/// the use cases can join what several services provide and say which one
/// failed.
///
/// # Examples
///
/// ```
/// use paapeos_core::ports::{CheckProvider, Sourced};
/// # use paapeos_core::{async_trait, model::Check, ports::ProviderResult};
/// # struct None_;
/// # #[async_trait] impl CheckProvider for None_ {
/// #     async fn checks(&self) -> ProviderResult<Vec<Check>> { Ok(vec![]) }
/// # }
/// use std::sync::Arc;
///
/// let checks: Sourced<dyn CheckProvider> = Sourced::new("uptime", Arc::new(None_));
/// assert_eq!(checks.source, "uptime");
/// ```
pub struct Sourced<T: ?Sized> {
    /// The id of the service.
    pub source: String,
    /// What it provides.
    pub provider: Arc<T>,
}

impl<T: ?Sized> Sourced<T> {
    /// `provider`, from the service `source`.
    pub fn new(source: impl Into<String>, provider: Arc<T>) -> Sourced<T> {
        Sourced {
            source: source.into(),
            provider,
        }
    }
}

impl<T: ?Sized> Clone for Sourced<T> {
    fn clone(&self) -> Sourced<T> {
        Sourced {
            source: self.source.clone(),
            provider: self.provider.clone(),
        }
    }
}

impl<T: ?Sized> std::ops::Deref for Sourced<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.provider
    }
}

/// The providers that are plugged in. Empty or `None` means "not
/// configured".
///
/// The composition root fills it from the service registry and hands it to
/// the use cases. Most capabilities are lists, in configuration order.
/// What a service plugs in carries its id ([`Sourced`]): the use cases
/// join what several services provide, keep each source's own outcome
/// (ADR 24) and can tell whose each provider is. The vault and the smart
/// home take one provider.
///
/// # Examples
///
/// ```
/// use paapeos_core::ports::Providers;
///
/// let nothing = Providers::default();
/// assert!(nothing.machines.is_empty() && nothing.models.is_empty());
/// ```
#[derive(Clone, Default)]
pub struct Providers {
    /// Machines and filesystems, from every metrics service.
    pub machines: Vec<Sourced<dyn MachineProvider>>,
    /// Firing alerts, from every alert manager.
    pub alerts: Vec<Sourced<dyn AlertProvider>>,
    /// Health checks, from every health-check tool.
    pub checks: Vec<Sourced<dyn CheckProvider>>,
    /// Every cluster, engine or hypervisor that runs workloads.
    pub cluster: Vec<Sourced<dyn ClusterProvider>>,
    /// What restarts workloads, per source. A write port: the use cases
    /// only call it for an operator, in an allowed scope, and audit it.
    pub control: Vec<Sourced<dyn WorkloadControl>>,
    /// What says why a workload is not running, per source.
    pub diagnostics: Vec<Sourced<dyn WorkloadDiagnostics>>,
    /// Replicated volumes, from every storage system.
    pub volumes: Vec<Sourced<dyn VolumeProvider>>,
    /// Every model source, in configuration order.
    pub models: Vec<Sourced<dyn ModelProvider>>,
    /// The password vault.
    pub vault: Option<Sourced<dyn VaultProvider>>,
    /// What checks whether apps and services answer.
    pub prober: Option<Arc<dyn AppProber>>,
    /// What resolves names on each DNS server.
    pub dns: Option<Arc<dyn DnsClient>>,
    /// Every code host, in configuration order.
    pub code: Vec<Sourced<dyn CodeProvider>>,
    /// Every media server, in configuration order.
    pub media: Vec<Sourced<dyn MediaProvider>>,
    /// Every download client and media manager queue, in configuration order.
    pub downloads: Vec<Sourced<dyn DownloadProvider>>,
    /// Every media manager's missing list, in configuration order.
    pub wanted: Vec<Sourced<dyn WantedProvider>>,
    /// Every request manager, in configuration order.
    pub requests: Vec<Sourced<dyn RequestProvider>>,
    /// Every indexer manager, in configuration order.
    pub indexers: Vec<Sourced<dyn IndexerProvider>>,
    /// Every subtitle manager, in configuration order.
    pub subtitles: Vec<Sourced<dyn SubtitleProvider>>,
    /// Every source of interface throughput, in configuration order.
    pub bandwidth: Vec<Sourced<dyn BandwidthProvider>>,
    /// Every speed test source, in configuration order.
    pub speed_tests: Vec<Sourced<dyn SpeedTestProvider>>,
    /// What probes the declared ports and health checks. Built in.
    pub network_prober: Option<Arc<dyn NetworkProber>>,
    /// What runs the built-in speed test, when it is enabled.
    pub speedtest_executor: Option<Arc<dyn SpeedTestExecutor>>,
    /// Every personal finance manager, in configuration order.
    pub finance: Vec<Sourced<dyn FinanceProvider>>,
    /// Every training log, in configuration order.
    pub fitness: Vec<Sourced<dyn FitnessProvider>>,
    /// Every reading server, in configuration order.
    pub reading: Vec<Sourced<dyn ReadingProvider>>,
    /// Every feed reader, in configuration order.
    pub news: Vec<Sourced<dyn NewsProvider>>,
    /// The smart home (ADR 26). A write port too: the use case acts only
    /// on what `[home]` allows, audited.
    pub home: Option<Sourced<dyn crate::home::HomeProvider>>,
    /// Every person's inbox, in configuration order (ADR 26). The use case
    /// shows each only to its own person.
    pub inboxes: Vec<Sourced<dyn crate::messages::InboxProvider>>,
    /// Every game library, in configuration order.
    pub games: Vec<Sourced<dyn crate::games::GameLibrary>>,
    /// Computers that stream games (ADR 50).
    pub gaming: Vec<Sourced<dyn crate::gaming::GamingComputer>>,
    /// Video converters with consoles behind them (ADR 61). A write port
    /// too: the use case acts only for an operator, audited.
    pub converters: Vec<Sourced<dyn crate::consoles::VideoConverter>>,
    /// Every code host that reads projects (ADR 37), by its service id.
    pub projects: Vec<Sourced<dyn crate::projects::ProjectSource>>,
    /// Every person's photo library, in configuration order (ADR 29). The
    /// use case shows each only to its own person.
    pub photos: Vec<crate::studio::photos::PhotoAccount>,
    /// Every image generator, in configuration order (ADR 29).
    pub images: Vec<crate::studio::images::GeneratorEntry>,
    /// Every source of files, in configuration order (ADR 36). The use case
    /// shows each only to its person or its readers.
    pub files: Vec<crate::files::FileSource>,
    /// Every DNS filter, in configuration order, by its service id.
    pub filters: Vec<crate::network::Source<dyn crate::network::DnsFilter>>,
    /// Every way into the lab from outside, in configuration order.
    pub access: Vec<crate::network::Source<dyn crate::network::AccessPath>>,
    /// Every firewall, in configuration order. Read only.
    pub firewalls: Vec<crate::network::Source<dyn crate::network::Firewall>>,
    /// Every issuer of the house's certificates, in configuration order
    /// (ADR 33). Read only.
    pub issuers: Vec<crate::network::Source<dyn crate::exposure::certs::CertificateIssuer>>,
    /// The issuers whose certificates paapeOS renews itself (ADR 55), by the
    /// same service ids. A write port: the use case calls it when one is due
    /// or an operator asks, never more than one try in each wait, audited.
    pub renewers: Vec<crate::network::Source<dyn crate::exposure::certs::CertificateRenewer>>,
    /// Every source of proxy and tunnel routes (ADR 33). Read only.
    pub routes: Vec<crate::network::Source<dyn crate::exposure::reach::PublishedRoutes>>,
    /// What applies a reach, per source (ADR 33). A write port: the use
    /// case calls it only when `[exposure] apply` is on, for an operator,
    /// confirmed and audited.
    pub enforcers: Vec<crate::network::Source<dyn crate::exposure::enforce::ReachEnforcer>>,
    /// Every repository of images and packages, in configuration order
    /// (ADR 91). A write port too: the use case copies and deletes only for
    /// an operator, confirmed and audited.
    pub packages: Vec<crate::network::Source<dyn crate::packages::PackageRepository>>,
}

/// A channel of the communications layer: one way to hand a message over
/// (e-mail, push, a webhook, the in-product list). An **outbound** port,
/// implemented once per adapter; the use case never knows which.
///
/// Delivering is split in two so that a restart never sends twice what
/// may have gone: [`prepare`](Channel::prepare) does everything short of
/// the hand-over (connect, authenticate, check the target, name the
/// recipient), then the use case records that the delivery is being sent,
/// and only then [`commit`](PreparedDelivery::commit) hands it over. An
/// adapter keeps the hand-over as small as its protocol allows: the end of
/// the mail's data, the one HTTP request.
///
/// # Examples
///
/// ```
/// use paapeos_core::async_trait;
/// use paapeos_core::comms::{AddressKind, Envelope, Outcome};
/// use paapeos_core::ports::{Channel, PreparedDelivery};
///
/// /// Takes everything; a channel for a test, not for the product.
/// struct Sink;
/// struct Ready;
///
/// #[async_trait]
/// impl PreparedDelivery for Ready {
///     async fn commit(self: Box<Self>) -> Outcome {
///         Outcome::delivered("taken")
///     }
/// }
///
/// #[async_trait]
/// impl Channel for Sink {
///     fn adapter(&self) -> &'static str { "sink" }
///     fn address_kind(&self) -> AddressKind { AddressKind::Fixed }
///     fn target(&self) -> String { "nowhere".into() }
///     async fn prepare(&self, _: &Envelope) -> Result<Box<dyn PreparedDelivery>, Outcome> {
///         Ok(Box::new(Ready))
///     }
/// }
/// ```
#[async_trait]
pub trait Channel: Send + Sync {
    /// The adapter's name, such as `smtp`.
    fn adapter(&self) -> &'static str;

    /// What kind of address it needs.
    fn address_kind(&self) -> crate::comms::AddressKind;

    /// The address used when the recipient has none of the right kind (a
    /// push channel's own topic).
    fn default_address(&self) -> Option<String> {
        None
    }

    /// Where it sends, for people: host and port, a URL without its query.
    /// Never a secret.
    fn target(&self) -> String;

    /// Whether handing a delivery over twice cannot show it twice: the
    /// in-product list, written in the store's own transaction. A delivery
    /// on such a channel found `sending` after a restart is simply sent
    /// again instead of becoming uncertain.
    fn exactly_once(&self) -> bool {
        false
    }

    /// Gets ready to hand `envelope` over. Nothing reaches the recipient.
    ///
    /// # Errors
    ///
    /// The outcome to record when it cannot get ready: deferred when it may
    /// work later (the server is down), failed when it never will (the
    /// address is refused by policy).
    async fn prepare(
        &self,
        envelope: &crate::comms::Envelope,
    ) -> Result<Box<dyn PreparedDelivery>, crate::comms::Outcome>;
}

/// A delivery a [`Channel`] got ready, waiting for the hand-over.
#[async_trait]
pub trait PreparedDelivery: Send {
    /// Hands it over and says how it went. Dropping it instead hands
    /// nothing over.
    async fn commit(self: Box<Self>) -> crate::comms::Outcome;
}

/// The durable outbox of the communications layer. A **write** port.
///
/// Every call is one transaction: a message is written with all its
/// deliveries or not at all, a delivery changes only from the version the
/// caller read (compare and swap), and the in-product list gets a
/// notification in the same transaction that marks its delivery
/// delivered.
#[async_trait]
pub trait OutboxStore: Send + Sync {
    /// Writes a message and its deliveries, unless one with the same
    /// recipient and deduplication key was written at or after
    /// `dedup_since`: then nothing is written and the earlier one is named.
    ///
    /// # Errors
    ///
    /// When the store cannot be used.
    async fn enqueue(
        &self,
        new: crate::comms::NewMessage,
    ) -> ProviderResult<crate::comms::Enqueued>;

    /// One message.
    ///
    /// # Errors
    ///
    /// When the store cannot be read.
    async fn message(
        &self,
        id: crate::comms::MessageId,
    ) -> ProviderResult<Option<crate::comms::StoredMessage>>;

    /// One delivery.
    ///
    /// # Errors
    ///
    /// When the store cannot be read.
    async fn delivery(
        &self,
        id: crate::comms::DeliveryId,
    ) -> ProviderResult<Option<crate::comms::Delivery>>;

    /// Deliveries, newest first.
    ///
    /// # Errors
    ///
    /// When the store cannot be read.
    async fn deliveries(
        &self,
        query: crate::comms::OutboxQuery,
    ) -> ProviderResult<Vec<crate::comms::Delivery>>;

    /// Waiting deliveries (pending or batched) due at or before `now`,
    /// soonest first, at most `limit`.
    ///
    /// # Errors
    ///
    /// When the store cannot be read.
    async fn due(&self, now: u64, limit: usize) -> ProviderResult<Vec<crate::comms::Delivery>>;

    /// Every delivery in the `sending` state.
    ///
    /// # Errors
    ///
    /// When the store cannot be read.
    async fn in_flight(&self) -> ProviderResult<Vec<crate::comms::Delivery>>;

    /// Replaces a delivery read at version `expected`; `false`, and nothing
    /// written, when it changed meanwhile. The store sets the new version.
    ///
    /// # Errors
    ///
    /// When the store cannot be used.
    async fn update(&self, delivery: crate::comms::Delivery, expected: u64)
        -> ProviderResult<bool>;

    /// Marks a delivery delivered and gives `notice` to its person in the
    /// notification centre, in one transaction, if the delivery is still at
    /// version `expected`. The notification takes the next number of the
    /// event log's sequence, so it is unique for the person and sorts with
    /// the centre's other notifications, but no event is written: a message
    /// for one person never reaches the event log or its streams.
    ///
    /// # Errors
    ///
    /// When the store cannot be used.
    async fn deliver_to_centre(
        &self,
        delivery: crate::comms::Delivery,
        expected: u64,
        notice: crate::comms::CentreNotice,
    ) -> ProviderResult<bool>;

    /// Writes a digest and marks the deliveries it collects merged into
    /// it, in one transaction; `None` when one of them changed meanwhile.
    ///
    /// # Errors
    ///
    /// When the store cannot be used.
    async fn merge_digest(
        &self,
        merge: crate::comms::DigestMerge,
    ) -> ProviderResult<Option<crate::comms::Enqueued>>;

    /// When the deliveries to `address` on `channel` that were delivered
    /// after `since` went, oldest first.
    ///
    /// # Errors
    ///
    /// When the store cannot be read.
    async fn sent_since(
        &self,
        channel: &str,
        address: &str,
        since: u64,
    ) -> ProviderResult<Vec<u64>>;

    /// What each channel did, by name.
    ///
    /// # Errors
    ///
    /// When the store cannot be read.
    async fn channel_stats(&self, channel: &str) -> ProviderResult<crate::comms::ChannelStats>;

    /// Removes, oldest first, at most `limit` messages whose every delivery
    /// has settled ([`DeliveryState::is_settled`](crate::comms::DeliveryState::is_settled))
    /// and last changed before `before`, with their deliveries; what is on
    /// its way or uncertain stays. Returns how many messages it removed.
    ///
    /// # Errors
    ///
    /// When the store cannot be used.
    async fn prune(&self, before: u64, limit: usize) -> ProviderResult<usize>;
}
