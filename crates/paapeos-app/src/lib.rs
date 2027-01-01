#![doc = include_str!("../README.md")]

use access::Decision;
use futures::future::join_all;
use paapeos_core::api::apps::{AppRefusal, AppRefusalKind};
use paapeos_core::config::{
    Actions, AgentEntry, AppEntry, Network as NetworkConfig, Networking as NetworkingConfig,
};
use paapeos_core::events::EventKind;
use paapeos_core::model::{
    service_state, time, Agent, App, AppSource, AuditEvent, AuditOutcome, Backup, Check, DnsAnswer,
    DnsName, DnsOutcome, DnsResolver, Health, HealthSample, IngressRoute, Jobs, Machine, Module,
    NetHealthStatus, PortStatus, Principal, ProbeOutcome, ServiceFacts, Workload, WorkloadKind,
    WorkloadRef,
};
use paapeos_core::ports::{
    AuditLog, EventSink, HealthHistory, ProviderError, ProviderResult, Sourced, StateStore,
};
use paapeos_core::presentation::i18n::Lang;
use paapeos_core::presentation::ui::{Block, Screen};
use paapeos_core::read_at::ReadAt;
use paapeos_core::section::{join, Failure, FailureKind, Joinable, SourceOutcome};
use paapeos_core::service::{Capability, ServiceInfo, ServiceStatus};
use paapeos_core::Section;
use std::collections::HashMap;
use std::future::Future;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

pub mod access;
pub mod actions;
mod alerts;
pub mod approvals;
pub mod apps;
mod attention;
pub mod audit;
pub mod code_place;
pub mod comms;
pub mod consoles;
pub mod credentials;
pub mod detect;
pub mod device_login;
pub mod device_notices;
pub mod domains;
pub mod events;
mod explain;
pub mod files;
pub mod forward_auth;
pub mod games;
pub mod games_send;
pub mod gaming;
pub mod home;
pub mod household;
pub mod kept_sessions;
mod machines;
mod media_asked;
pub mod media_catalog;
mod media_follow;
pub mod media_page;
pub mod media_requests;
pub mod media_search;
pub mod media_subtitles;
pub mod media_titles;
mod media_told;
mod media_wanted;
pub mod media_watch;
pub mod messages;
pub mod network;
pub mod network_place;
pub mod notices;
pub mod on_purpose;
pub mod openid;
pub mod packages;
pub mod passwords;
pub mod people;
pub mod personal;
pub mod play;
pub mod pool;
pub mod projects;
pub mod reports;
pub mod screens;
pub mod second_factor;
mod sectors;
pub mod security;
pub mod sessions;
pub mod settings;
pub mod shell;
pub mod sign_in;
pub mod sites;
pub mod speedtest;
pub mod sso;
pub mod studio;
pub mod study;
mod told_once;
mod topology;
pub mod updates;
pub mod whereabouts;
pub mod workloads;

pub use paapeos_core::ports::Providers;

/// The aggregates each use case returns. They are defined in
/// [`paapeos_core::api`], so a client reads them without this crate.
pub use paapeos_core::api::{
    Attention, AttentionKind, BuiltinSpeedTest, CheckHistory, CheckSummary, Code, CodeHost, Dns,
    Infra, MachineLearning, Media, MediaServer, MediaSource, ModelSource, Monitoring, NetSource,
    Network, Networking, Overview, Snapshot, Storage, Vault,
};

/// How long the result of probing the apps and agents is reused. Probing sends
/// one request per app, so it must not run once per page view.
const PROBE_TTL: Duration = Duration::from_secs(15);
/// How long the DNS comparison is reused: one question per name per server.
const DNS_TTL: Duration = Duration::from_secs(30);

/// How long a module's data is reused when it comes from providers that
/// answer fast and change often (metrics, the cluster, alerts).
const DATA_TTL: Duration = Duration::from_secs(10);
/// How old a reading may be to count as a new sample of the health: a page
/// opened a moment ago is not asked for again, and two samples are two.
const SAMPLE_AGE: Duration = Duration::from_secs(5);
/// How long slow-changing data is reused: media, repositories, models, the vault.
const SLOW_TTL: Duration = Duration::from_secs(30);
/// How much older than its period a value may be to be given while another is
/// loaded. Past it the reader waits: after hours without one, the first two
/// readers would be given what was so hours ago.
const LATE: Duration = Duration::from_secs(60);
/// How many health samples a service's sparkline shows.
pub const TREND_POINTS: usize = 60;

/// The most samples read for the last day of one service: one every half a
/// minute, with room to spare.
const DAY_SAMPLES: usize = 3000;
/// How many probes or lookups run at the same time.
pub const PARALLEL: usize = 16;

/// A value that is expensive to produce, reused for a while.
///
/// One load runs at a time. While it runs, other readers get the previous
/// value if there is one that is not older than [`LATE`] says (stale while
/// revalidate), and wait for the load only when there is nothing to give them
/// yet. A load that is cancelled
/// leaves the previous value in place.
struct Cached<T> {
    ttl: Duration,
    slot: std::sync::Mutex<Option<(Instant, T)>>,
    /// When the value was loaded, by the clock on the wall.
    loaded: std::sync::Mutex<Option<(Instant, u64)>>,
    loading: Mutex<()>,
    /// How many times it was forgotten: a load that began before the last
    /// time says how things were then, and is not kept.
    cleared: std::sync::atomic::AtomicU64,
}

impl<T: Clone> Cached<T> {
    fn new(ttl: Duration) -> Cached<T> {
        Cached {
            ttl,
            slot: std::sync::Mutex::new(None),
            loaded: std::sync::Mutex::new(None),
            loading: Mutex::new(()),
            cleared: std::sync::atomic::AtomicU64::new(0),
        }
    }

    /// The value, if one was loaded within `max_age`, and when it was.
    fn peek_at(&self, max_age: Option<Duration>) -> Option<(Instant, T)> {
        let slot = self
            .slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        slot.as_ref()
            .filter(|(loaded_at, _)| max_age.is_none_or(|age| loaded_at.elapsed() < age))
            .cloned()
    }

    fn store(&self, at: Instant, value: T) {
        let wall = time::now_unix().saturating_sub(at.elapsed().as_secs());
        *self
            .loaded
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((at, wall));
        *self
            .slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((at, value));
    }

    async fn get<F, Fut>(&self, load: F) -> T
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = T>,
    {
        self.get_at(self.ttl, load).await.1
    }

    /// The value, and when it was read as whoever is given it is told.
    async fn read<F, Fut>(&self, load: F) -> (Option<ReadAt>, T)
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = T>,
    {
        let (at, value) = self.get_at(self.ttl, load).await;
        (Some(self.said(at)), value)
    }

    /// `at` as whoever is given what was loaded then is told.
    fn said(&self, at: Instant) -> ReadAt {
        let loaded = *self
            .loaded
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // Another one was loaded meanwhile: counted back from now.
        let back = || time::now_unix().saturating_sub(at.elapsed().as_secs());
        let same = loaded.filter(|(own, _)| *own == at);
        ReadAt::new(same.map_or_else(back, |(_, wall)| wall), self.ttl.as_secs())
    }

    /// The value and when it was loaded, loading it when it is older than
    /// `max_age`.
    async fn get_at<F, Fut>(&self, max_age: Duration, load: F) -> (Instant, T)
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = T>,
    {
        if let Some(fresh) = self.peek_at(Some(max_age)) {
            return fresh;
        }
        let _guard = match self.loading.try_lock() {
            Ok(guard) => guard,
            Err(_) => {
                if let Some(stale) = self.peek_at(Some(self.ttl.max(max_age) + LATE)) {
                    return stale;
                }
                let guard = self.loading.lock().await;
                if let Some(fresh) = self.peek_at(Some(max_age)) {
                    return fresh;
                }
                guard
            }
        };
        self.load(load).await
    }

    /// The value, waiting for the load under way when the last one is older
    /// than its time: for whoever is not told how old it is.
    async fn get_fresh<F, Fut>(&self, load: F) -> T
    where
        F: Fn() -> Fut,
        Fut: Future<Output = T>,
    {
        if let Some((_, fresh)) = self.peek_at(Some(self.ttl)) {
            return fresh;
        }
        let _guard = self.loading.lock().await;
        if let Some((_, fresh)) = self.peek_at(Some(self.ttl)) {
            return fresh;
        }
        // What was forgotten while it was loaded says how things were before:
        // it is loaded again, and nobody is given it here.
        let cleared = || self.cleared.load(std::sync::atomic::Ordering::SeqCst);
        loop {
            let before = cleared();
            let (_, value) = self.load(&load).await;
            if cleared() == before {
                return value;
            }
        }
    }

    /// Loads it and keeps it. Whoever calls it holds `loading`.
    async fn load<F, Fut>(&self, load: F) -> (Instant, T)
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = T>,
    {
        let cleared = || self.cleared.load(std::sync::atomic::Ordering::SeqCst);
        let before = cleared();
        let value = load().await;
        let at = Instant::now();
        let mut slot = self
            .slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if cleared() == before {
            *slot = Some((at, value.clone()));
        }
        (at, value)
    }

    /// Forgets the value, so the next reader loads it again.
    fn clear(&self) {
        let mut slot = self
            .slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.cleared
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        *slot = None;
    }
}

/// The modules' data, each reused for a short while so that a page, the JSON
/// API, the context for agents and the MCP tools share one load instead of
/// asking every provider once per request.
struct Caches {
    overview: Cached<attention::Looked>,
    infra: Cached<Infra>,
    memory: Cached<Section<Vec<paapeos_core::model::WorkloadMemory>>>,
    relations: Cached<topology::Discovered>,
    /// What the proxies publish, and whether one of them did not answer.
    routes: Cached<(Arc<paapeos_core::exposure::reach::Published>, bool)>,
    whereabouts: Cached<Arc<paapeos_core::whereabouts::Clues>>,
    storage: Cached<Storage>,
    network: Cached<Network>,
    networking: Cached<Networking>,
    machine_learning: Cached<MachineLearning>,
    media: Cached<Media>,
    code: Cached<Code>,
    vault: Cached<Vault>,
}

impl Caches {
    fn new() -> Caches {
        Caches {
            overview: Cached::new(DATA_TTL),
            infra: Cached::new(DATA_TTL),
            memory: Cached::new(DATA_TTL),
            relations: Cached::new(DATA_TTL),
            routes: Cached::new(SLOW_TTL),
            whereabouts: Cached::new(DATA_TTL),
            storage: Cached::new(DATA_TTL),
            network: Cached::new(DATA_TTL),
            networking: Cached::new(PROBE_TTL),
            machine_learning: Cached::new(SLOW_TTL),
            media: Cached::new(SLOW_TTL),
            code: Cached::new(SLOW_TTL),
            vault: Cached::new(SLOW_TTL),
        }
    }
}

/// Runs `futures` with at most `limit` of them at a time, keeping their order.
///
/// The futures are collected before the first one runs, so the returned
/// future holds no iterator (and no closure) across an await.
fn bounded<I, F, T>(futures: I, limit: usize) -> impl Future<Output = Vec<T>>
where
    I: IntoIterator<Item = F>,
    F: Future<Output = T>,
{
    use futures::stream::StreamExt;
    let futures: Vec<F> = futures.into_iter().collect();
    futures::stream::iter(futures)
        .buffered(limit.max(1))
        .collect::<Vec<T>>()
}

/// Why an action came back without an audited outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ActionError {
    /// The outcome could not be written to the audit log. When the request
    /// itself cannot be recorded, nothing was done; when only the result
    /// cannot, the message says what happened.
    NotAudited(String),
    /// The caller asked for more actions than [`ActionLimit`] allows; nothing
    /// was tried. Only the first attempt over the limit in a window is
    /// recorded, so a flood cannot fill the audit log.
    TooMany {
        /// When the caller may try again.
        retry_after: Duration,
    },
}

impl std::fmt::Display for ActionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ActionError::NotAudited(message) => f.write_str(message),
            ActionError::TooMany { retry_after } => write!(
                f,
                "too many actions in a short time: try again in {} s",
                retry_after.as_secs().max(1)
            ),
        }
    }
}

impl std::error::Error for ActionError {}

/// How many actions one caller may ask for in a window of time, refusals
/// included.
///
/// Every attempt is audited, so without a limit any signed-in caller, even a
/// viewer, could write events as fast as it can send requests: pushing real
/// events out of a bounded log, or growing a file without end. Callers are
/// the configured tokens, so the limiter holds one small entry per token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActionLimit {
    /// Attempts allowed in each window.
    pub burst: u32,
    /// The length of a window.
    pub window: Duration,
}

impl ActionLimit {
    /// Of one person's personal actions in one app: 60 a minute, in a window
    /// of their own. Somebody goes through a list ticking, untick included,
    /// faster than ten a minute; one a second is still no flood, and it takes
    /// nothing from their other actions.
    pub const PERSONAL: ActionLimit = ActionLimit {
        burst: 60,
        window: Duration::from_secs(60),
    };
}

impl Default for ActionLimit {
    /// 10 attempts a minute: far above what a person or an agent restarting
    /// workloads needs, and at most 11 audit events a minute per token.
    fn default() -> ActionLimit {
        ActionLimit {
            burst: 10,
            window: Duration::from_secs(60),
        }
    }
}

/// Attempts of each caller in its current window.
#[derive(Default)]
struct Throttle {
    windows: std::sync::Mutex<HashMap<String, (Instant, u32)>>,
}

/// What the throttle says about one attempt.
#[derive(Debug, PartialEq, Eq)]
enum Admission {
    /// Within the limit.
    Allowed,
    /// The first attempt over the limit in this window: refuse and record it.
    FirstOver(Duration),
    /// Over the limit again: refuse without recording.
    Over(Duration),
}

impl Throttle {
    fn admit(&self, actor: &str, limit: ActionLimit, now: Instant) -> Admission {
        let mut windows = self
            .windows
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        windows.retain(|_, (start, _)| now.duration_since(*start) < limit.window);
        let (start, count) = windows.entry(actor.to_string()).or_insert((now, 0));
        *count = count.saturating_add(1);
        let retry_after = limit.window.saturating_sub(now.duration_since(*start));
        if *count <= limit.burst {
            Admission::Allowed
        } else if *count == limit.burst.saturating_add(1) {
            Admission::FirstOver(retry_after)
        } else {
            Admission::Over(retry_after)
        }
    }

    /// Whether the window of `actor` is used up, without counting: the next
    /// attempt is over the limit until it ends.
    fn over(&self, actor: &str, limit: ActionLimit, now: Instant) -> bool {
        let windows = self
            .windows
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        windows.get(actor).is_some_and(|(start, count)| {
            now.duration_since(*start) < limit.window && *count >= limit.burst
        })
    }
}

/// The audit name of a rolling restart.
pub const RESTART_ACTION: &str = "workload.restart";

/// The audit name of a restart seen through: every replica ready again,
/// or not in time (ADR 23).
pub const RESTART_READY_ACTION: &str = "workload.restart.ready";

/// Longest target text written to the audit log.
const TARGET_LIMIT: usize = 300;

/// How many samples in a row tell a change, unless the configuration says.
const CONFIRM: u32 = 2;

/// The apps as probed, and whether every source of apps answered: one that
/// did not leaves its apps out without a word.
#[derive(Clone)]
struct Probed {
    apps: Section<Vec<App>>,
    discovered: bool,
}

/// The use cases of paapeOS: one method per module, over the configured
/// [`Providers`].
///
/// Each method asks its providers concurrently, each call with the time
/// limit given to [`Service::new`], and turns every answer into a
/// [`Section`]: ready, failed (with the reason) or not configured. A slow or
/// broken provider never stops the rest of a page. Module data is reused for
/// a few seconds, so the web pages, the JSON API, the MCP tools and the
/// context for agents share one load.
///
/// Built once at start-up by the composition root, with the `with_*` methods
/// adding what the configuration file declares.
///
/// # Examples
///
/// ```
/// use paapeos_app::{Providers, Service};
/// use std::time::Duration;
///
/// let service = Service::new(Providers::default(), Vec::new(), Duration::from_secs(3));
/// let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
/// let overview = runtime.block_on(service.overview());
/// // Nothing is configured, so nothing needs attention.
/// assert!(overview.attention.is_empty());
/// # Ok::<(), std::io::Error>(())
/// ```
pub struct Service {
    providers: Providers,
    /// Pictures of titles read last, shared with the views.
    pictures: Arc<media_titles::PictureCache>,
    /// Which titles the house does not have were shown, and to whom; shared
    /// with the views.
    wanted: Arc<media_wanted::Wanteds>,
    actions: Actions,
    audit_log: Option<Arc<dyn AuditLog>>,
    media_request_sessions: Vec<String>,
    /// What was asked of the players of the media servers (ADR 62).
    watches: Arc<media_watch::Watches>,
    watch_wait: media_watch::Wait,
    /// What the catalogues said opens a title, for a while.
    opens: Arc<media_follow::Opens>,
    health_history: Option<Arc<dyn HealthHistory>>,
    // Named by its path: its `record` and `recent` would clash with those of
    // the other stores where they are in scope together.
    measures: Option<Arc<dyn paapeos_core::ports::MeasureHistory>>,
    retention: Option<Duration>,
    declared_apps: Vec<AppEntry>,
    /// The machines by the names people gave them.
    inventory: Vec<paapeos_core::config::HostEntry>,
    declared_agents: Vec<AgentEntry>,
    network: NetworkConfig,
    networking: NetworkingConfig,
    state_store: Option<Arc<dyn StateStore>>,
    speedtest_handle: Arc<speedtest::SpeedTestHandle>,
    limit: Duration,
    apps_cache: Cached<Probed>,
    agents_cache: Cached<Section<Vec<Agent>>>,
    dns_cache: Cached<Section<Dns>>,
    services: Vec<ServiceInfo>,
    services_cache: Cached<Vec<ServiceStatus>>,
    caches: Caches,
    pool: Option<Arc<pool::Pool>>,
    comms: Option<Arc<comms::Comms>>,
    action_limit: ActionLimit,
    throttle: Arc<Throttle>,
    operations: Arc<actions::Operations>,
    follow: actions::Follow,
    /// The wake-ups of gaming computers being waited for (ADR 50).
    wakes: Arc<gaming::Wakes>,
    /// The video converters being changed, and what each last said (ADR 61).
    converters: Arc<consoles::Converters>,
    /// The games sent to televisions, waiting for an answer (ADR 50).
    sends: Arc<games_send::Sends>,
    /// What was started on the gaming computers (ADR 50).
    played: Arc<play::Played>,
    /// The subtitles asked for lately.
    subtitle_asks: Arc<media_subtitles::Asks>,
    apps: Option<Arc<apps::Apps>>,
    notifier: Option<Arc<events::Notifier>>,
    /// One change of the reports at a time (ADR 60), shared with the views.
    report_writes: Arc<Mutex<()>>,
    events: Option<Arc<dyn EventSink>>,
    shell: Option<Arc<shell::Shell>>,
    /// What was told of each service and of what needs attention, and the
    /// samples since that say otherwise (ADR 63).
    confirm: Arc<Mutex<events::confirm::Confirm>>,
    /// What each source of alerts last said, for when it does not answer.
    alerts: Arc<alerts::Memory>,
    /// Since when the pending sectors of each disk are that many.
    sectors: Arc<sectors::Sectors>,
    /// What was stopped on purpose, and does not alarm.
    on_purpose: Arc<on_purpose::Marks>,
    /// The smart home: `[home]` and the last read (ADR 26).
    home: home::HomePart,
    /// Where study decks and cards are kept (ADR 26).
    study: Option<Arc<dyn paapeos_core::study::StudyStore>>,
    /// The Studio's workflows, presets, engines and projects (ADR 29).
    studio: studio::Studio,
    /// Updates: what is old or vulnerable, and fixing it (ADR 34).
    updates: Option<Arc<updates::Updates>>,
    /// The programs kept for devices (ADR 59), also while updates are off.
    programs: Option<Arc<updates::Programs>>,
    /// The network that measures itself (ADR 94).
    detector: Option<Arc<detect::Detector>>,
    /// The sections, built-in and declared: who among the household sees
    /// the home and the games (ADR 31).
    sections: paapeos_core::sections::SectionCatalog,
    /// Settings changed from paapeOS (ADR 30).
    settings: Option<Arc<settings::Settings>>,
    /// The people who sign in, their sessions and credentials.
    people: Option<Arc<dyn people::Directory>>,
    /// `[interface]`: the default theme, the sections' layout.
    interface: paapeos_core::settings::Interface,
    /// Reads the certificates the settings screens watch.
    certificates: Option<Arc<dyn paapeos_core::settings::CertificateWatch>>,
    /// The Security module (ADR 33).
    security: security::SecurityPart,
    /// The applications a reverse proxy asks about, and what is seen of
    /// each (ADR 85).
    sign_in: sign_in::SignInPart,
    /// What reading and writing files share over every request (ADR 36, 93).
    files_part: Arc<files::FilesPart>,
    /// The language of what is written with no reader to ask (`[server]
    /// default_lang`).
    language: Lang,
    /// `[access]`: who reaches each service and link (ADR 49).
    access: Arc<paapeos_core::access::AccessPolicy>,
    /// What it was cut from, when this is the view of some callers.
    view: Option<access::View>,
}

/// Runs one provider call with a time limit and turns the outcome into a section.
///
/// A provider that does not offer the call ([`ProviderError::Unsupported`])
/// is not configured for it: there is nothing to fix on its side.
async fn section<T, F>(call: Option<F>, limit: Duration) -> Section<T>
where
    F: Future<Output = ProviderResult<T>>,
{
    match call {
        None => Section::NotConfigured,
        Some(future) => match tokio::time::timeout(limit, future).await {
            Ok(Ok(value)) => Section::Ready(value),
            Ok(Err(ProviderError::Unsupported(_))) => Section::NotConfigured,
            Ok(Err(error)) => Section::Failed(Failure::from(&error)),
            Err(_) => Section::Failed(Failure::new(FailureKind::Timeout, "timed out")),
        },
    }
}

/// Asks every source in `list` with `call`, each under the time limit and
/// all at once, and joins their answers for `part` (ADR 24): the items of
/// every source that answered, and how each one did.
async fn joined<'a, P, T, F, Fut>(
    list: &'a [Sourced<P>],
    part: &str,
    limit: Duration,
    call: F,
) -> (Section<T>, Vec<SourceOutcome>)
where
    P: ?Sized,
    T: Joinable,
    F: Fn(&'a Sourced<P>) -> Fut,
    Fut: Future<Output = ProviderResult<T>>,
{
    join(part, asked(list, limit, call).await)
}

/// Asks as [`joined`] does, and keeps what each source gave apart.
async fn asked<'a, P, T, F, Fut>(
    list: &'a [Sourced<P>],
    limit: Duration,
    call: F,
) -> attention::Asked<T>
where
    P: ?Sized,
    F: Fn(&'a Sourced<P>) -> Fut,
    Fut: Future<Output = ProviderResult<T>>,
{
    join_all(list.iter().map(|source| {
        let call = call(source);
        async move { (source.source.clone(), section(Some(call), limit).await) }
    }))
    .await
}

/// Every workload of every source, each with the id of the source it came
/// from.
async fn all_workloads(
    providers: &Providers,
    limit: Duration,
) -> (Section<Vec<Workload>>, Vec<SourceOutcome>) {
    joined(
        &providers.cluster,
        "workloads",
        limit,
        |source| async move {
            let mut workloads = source.workloads().await?;
            for workload in &mut workloads {
                workload.source.clone_from(&source.source);
            }
            Ok(workloads)
        },
    )
    .await
}

/// The scheduled jobs that copy data, as the Storage screen shows them. A job
/// with its name or a label saying backup, and the machine it names when a
/// label or its name says one.
fn backups_of(jobs: &Jobs, machines: &[String]) -> Vec<Backup> {
    let mut backups: Vec<Backup> = Vec::new();
    for job in jobs.scheduled.iter().filter(|job| job.is_backup()) {
        let name = job.machine(machines).unwrap_or_else(|| job.name.clone());
        let next = Backup {
            name,
            namespace: (!job.namespace.is_empty()).then(|| job.namespace.clone()),
            last_success: job.last_success.clone(),
            every_seconds: job.every_seconds(),
            suspended: job.suspended,
        };
        let same = backups.iter_mut().find(|one| {
            one.name.eq_ignore_ascii_case(&next.name) && one.namespace == next.namespace
        });
        match same {
            Some(one) => {
                if next.last_success.as_deref() > one.last_success.as_deref() {
                    one.last_success = next.last_success;
                }
                one.every_seconds = one.every_seconds.or(next.every_seconds);
                one.suspended = one.suspended && next.suspended;
            }
            None => backups.push(next),
        }
    }
    backups.sort_by(|a, b| a.name.cmp(&b.name).then(a.namespace.cmp(&b.namespace)));
    backups
}

/// A name as people write it: letters and digits, lowercase.
fn folded_name(name: &str) -> String {
    name.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// The adapter of a program known by its page alone: it names no product.
const PAGE_ADAPTER: &str = "web";

/// How well `candidate` names `service`, one of `all`: its id, its name, or
/// its adapter when no other service has the same one.
fn service_name_rank(
    all: &[ServiceInfo],
    service: &ServiceInfo,
    candidate: &str,
    offset: u8,
) -> Option<u8> {
    let candidate = folded_name(candidate);
    if candidate.is_empty() {
        return None;
    }
    let alike = all.iter().filter(|one| one.adapter == service.adapter);
    let own_adapter = service.adapter != PAGE_ADAPTER && alike.count() < 2;
    let adapter = if own_adapter {
        service.adapter.as_str()
    } else {
        ""
    };
    for (at, own) in [service.id.as_str(), &service.name, adapter]
        .into_iter()
        .enumerate()
    {
        if !own.is_empty() && folded_name(own) == candidate {
            return u8::try_from(at).ok().map(|at| offset + at);
        }
    }
    None
}

/// How well a check of monitoring names `service`: its name, then its group.
fn check_rank(all: &[ServiceInfo], service: &ServiceInfo, check: &Check) -> Option<u8> {
    service_name_rank(all, service, &check.name, 0)
        .or_else(|| service_name_rank(all, service, &check.group, 10))
}

/// How well a workload names `service`: its name, then its scope.
fn workload_rank(all: &[ServiceInfo], service: &ServiceInfo, workload: &Workload) -> Option<u8> {
    service_name_rank(all, service, &workload.name, 0)
        .or_else(|| service_name_rank(all, service, &workload.scope, 10))
}

impl Service {
    /// A service over `providers`, with the apps declared in `[[apps]]` and a
    /// time `limit` for every call to a provider.
    pub fn new(providers: Providers, declared_apps: Vec<AppEntry>, limit: Duration) -> Service {
        Service {
            providers,
            pictures: Arc::default(),
            wanted: Arc::default(),
            actions: Actions::default(),
            audit_log: None,
            media_request_sessions: Vec::new(),
            watches: Arc::default(),
            watch_wait: media_watch::Wait::default(),
            opens: Arc::default(),
            health_history: None,
            measures: None,
            retention: None,
            declared_apps,
            inventory: Vec::new(),
            declared_agents: Vec::new(),
            network: NetworkConfig::default(),
            networking: NetworkingConfig::default(),
            state_store: None,
            speedtest_handle: Arc::new(speedtest::SpeedTestHandle::new()),
            limit,
            apps_cache: Cached::new(PROBE_TTL),
            agents_cache: Cached::new(PROBE_TTL),
            dns_cache: Cached::new(DNS_TTL),
            services: Vec::new(),
            services_cache: Cached::new(PROBE_TTL),
            caches: Caches::new(),
            pool: None,
            comms: None,
            action_limit: ActionLimit::default(),
            throttle: Arc::default(),
            operations: Arc::default(),
            follow: actions::Follow::default(),
            wakes: Arc::default(),
            converters: Arc::default(),
            sends: Arc::default(),
            played: Arc::default(),
            subtitle_asks: Arc::default(),
            apps: None,
            notifier: None,
            report_writes: Arc::default(),
            events: None,
            shell: None,
            confirm: Arc::new(Mutex::new(events::confirm::Confirm::new(CONFIRM, false))),
            alerts: Arc::default(),
            sectors: Arc::default(),
            on_purpose: Arc::default(),
            home: home::HomePart::default(),
            study: None,
            studio: studio::Studio::default(),
            updates: None,
            programs: None,
            detector: None,
            sections: paapeos_core::sections::SectionCatalog::default(),
            settings: None,
            people: None,
            interface: paapeos_core::settings::Interface::default(),
            certificates: None,
            security: security::SecurityPart::default(),
            sign_in: sign_in::SignInPart::default(),
            files_part: Arc::default(),
            language: Lang::En,
            access: Arc::default(),
            view: None,
        }
    }

    /// Reads the certificates the settings screens watch.
    #[must_use]
    pub fn with_certificates(
        mut self,
        watch: Arc<dyn paapeos_core::settings::CertificateWatch>,
    ) -> Service {
        self.certificates = Some(watch);
        self
    }

    /// Keeps what `previous` remembers across a rebuild (ADR 30): the
    /// operations of the catalog, the throttle of actions, and what was
    /// told of each service, so applying settings live neither forgets an
    /// operation nor lets anyone act again sooner.
    #[must_use]
    pub fn carried_from(mut self, previous: &Service) -> Service {
        self.operations = previous.operations.clone();
        self.throttle = previous.throttle.clone();
        self.wakes = previous.wakes.clone();
        self.confirm = previous.confirm.clone();
        self.alerts = previous.alerts.clone();
        self.sectors = previous.sectors.clone();
        self.on_purpose = previous.on_purpose.clone();
        self.converters = previous.converters.clone();
        self.sends = previous.sends.clone();
        self.played = previous.played.clone();
        self.subtitle_asks = previous.subtitle_asks.clone();
        self.files_part = previous.files_part.clone();
        self
    }

    /// The settings changed from paapeOS (ADR 30).
    #[must_use]
    pub fn with_settings(mut self, settings: Arc<settings::Settings>) -> Service {
        self.settings = Some(settings);
        self
    }

    /// The settings' use cases, when built.
    #[must_use]
    pub fn settings(&self) -> Option<&Arc<settings::Settings>> {
        self.settings.as_ref()
    }

    /// The people who sign in, as authentication keeps them.
    #[must_use]
    pub fn with_people(mut self, people: Arc<dyn people::Directory>) -> Service {
        self.people = Some(people);
        self
    }

    /// The people, when given.
    #[must_use]
    pub fn people(&self) -> Option<&Arc<dyn people::Directory>> {
        self.people.as_ref()
    }

    /// `[interface]`: the default theme and the sections' layout.
    #[must_use]
    pub fn with_interface(mut self, interface: paapeos_core::settings::Interface) -> Service {
        self.interface = interface;
        self
    }

    /// `[interface]`.
    #[must_use]
    pub fn interface(&self) -> &paapeos_core::settings::Interface {
        &self.interface
    }

    /// The apps' use cases (ADR 13). Without them, the apps' routes say
    /// that apps are off.
    #[must_use]
    pub fn with_apps(mut self, apps: Arc<apps::Apps>) -> Service {
        self.apps = Some(apps);
        self
    }

    /// The installed apps' use cases, when built.
    #[must_use]
    pub fn installed_apps(&self) -> Option<&Arc<apps::Apps>> {
        self.apps.as_ref()
    }

    /// The installed apps' requests that wait for the reader `tx` is for.
    /// A program's credential reads none.
    pub async fn app_requests(
        &self,
        tx: &screens::Texts<'_>,
    ) -> Vec<paapeos_core::api::apps::AppRequest> {
        let Some(apps) = &self.apps else {
            return Vec::new();
        };
        apps.requests(tx)
            .await
            .map(|list| list.requests)
            .unwrap_or_default()
    }

    /// The requests of installed apps waiting for the reader as one panel
    /// of blocks; nothing when no app has one.
    pub async fn app_request_blocks(&self, tx: &screens::Texts<'_>) -> Vec<Block> {
        let Some(apps) = &self.apps else {
            return Vec::new();
        };
        apps.request_blocks(tx).await
    }

    /// What each person keeps of the visual shell (ADR 27). Without it,
    /// the shell draws the defaults and keeps nothing.
    #[must_use]
    pub fn with_shell(mut self, shell: Arc<shell::Shell>) -> Service {
        self.shell = Some(shell);
        self
    }

    /// The visual shell's preferences, when built.
    #[must_use]
    pub fn shell(&self) -> Option<&Arc<shell::Shell>> {
        self.shell.as_ref()
    }

    /// The notification centre and the bus it reads (ADR 15). Built-in
    /// modules publish on that bus: a service's change of health and every
    /// audited restart.
    #[must_use]
    pub fn with_notifier(mut self, notifier: Arc<events::Notifier>) -> Service {
        self.events = Some(notifier.bus().clone());
        self.notifier = Some(notifier);
        self
    }

    /// How many samples in a row tell a change of health or of what needs
    /// attention (`[events] confirm`), and whether the state store given with
    /// [`with_state`](Self::with_state) outlives a restart: then what was
    /// told is remembered there, and a start tells what changed while the
    /// server was off (ADR 63).
    #[must_use]
    pub fn with_confirmation(mut self, samples: u32, persistent: bool) -> Service {
        let remembers = persistent && self.state_store.is_some();
        self.confirm = Arc::new(Mutex::new(events::confirm::Confirm::new(
            samples, remembers,
        )));
        self
    }

    /// The language of the notices written with no reader to ask: the
    /// server's (`[server] default_lang`). English until it is called.
    #[must_use]
    pub fn with_language(mut self, language: Lang) -> Service {
        self.language = language;
        self
    }

    /// The notification centre, when built.
    #[must_use]
    pub fn notifier(&self) -> Option<&Arc<events::Notifier>> {
        self.notifier.as_ref()
    }

    async fn publish(&self, kind: EventKind) {
        if let Some(events) = &self.events {
            // A publish that fails is counted by the bus; what it reports
            // is already recorded where it belongs.
            let _ = events.publish(kind).await;
        }
    }

    /// Publishes that an audited action ended.
    async fn ran(&self, event: &AuditEvent) {
        self.publish(EventKind::ActionRan {
            action: event.action.clone(),
            target: event.target.clone(),
            actor: event.actor.clone(),
            outcome: event.outcome.clone(),
        })
        .await;
    }

    /// The data of `capability`, for the app that holds `secret`, when the
    /// app is enabled and was granted it (ADR 14). The use case decides;
    /// the web layer only passes the secret on.
    ///
    /// # Errors
    ///
    /// [`apps::AppError`]: apps are off, the secret is no app's, the app is
    /// disabled, or it was not granted the capability.
    pub async fn read_for_app(
        &self,
        secret: &str,
        capability: Capability,
    ) -> Result<serde_json::Value, apps::AppError> {
        // Personal data is never an app's to read, whatever it was granted
        // (ADR 25).
        if capability.personal() {
            return Err(apps::AppError::Refused(AppRefusal::new(
                AppRefusalKind::NotGranted,
                "personal data is never read by apps",
            )));
        }
        let Some(apps) = &self.apps else {
            return Err(apps::AppError::Refused(AppRefusal::new(
                AppRefusalKind::Off,
                "apps are off: set [app_platform] enabled = true",
            )));
        };
        apps.authorize_read(secret, capability).await?;
        let json = |value: Result<serde_json::Value, serde_json::Error>| {
            value.map_err(|error| apps::AppError::Unavailable(error.to_string()))
        };
        match capability {
            Capability::Machines => {
                let (infra, storage) = tokio::join!(self.infra(), self.storage());
                json(Ok(serde_json::json!({
                    "machines": infra.machines,
                    "filesystems": storage.filesystems,
                    "pools": storage.pools,
                    "disks": storage.disks,
                })))
            }
            Capability::Alerts => json(serde_json::to_value(self.monitoring().await.alerts)),
            Capability::Checks => json(serde_json::to_value(self.monitoring().await.checks)),
            Capability::Cluster => {
                let infra = self.infra().await;
                json(Ok(serde_json::json!({
                    "nodes": infra.nodes,
                    "workloads": infra.workloads,
                    "jobs": infra.jobs,
                })))
            }
            Capability::Volumes => {
                let storage = self.storage().await;
                json(Ok(serde_json::json!({
                    "claims": storage.claims,
                    "volumes": storage.volumes,
                })))
            }
            Capability::Models => json(serde_json::to_value(self.machine_learning().await.sources)),
            Capability::Vault => json(serde_json::to_value(self.vault().await.status)),
            Capability::Code => json(serde_json::to_value(self.code().await.hosts)),
            Capability::Media => json(serde_json::to_value(self.media().await.servers)),
            Capability::Downloads => json(serde_json::to_value(self.media().await.downloads)),
            Capability::Wanted => json(serde_json::to_value(self.media().await.wanted)),
            Capability::Requests => json(serde_json::to_value(self.media().await.requests)),
            Capability::Indexers => json(serde_json::to_value(self.media().await.indexers)),
            Capability::Subtitles => json(serde_json::to_value(self.media().await.subtitles)),
            Capability::Bandwidth => json(serde_json::to_value(self.networking().await.bandwidth)),
            Capability::SpeedTests => {
                json(serde_json::to_value(self.networking().await.speed_tests))
            }
            // What the house is like, without the actions of any person.
            Capability::Home => json(serde_json::to_value(self.home_state().await)),
            Capability::Games => json(serde_json::to_value(self.game_libraries().await)),
            Capability::GamingComputers => {
                json(serde_json::to_value(self.gaming_computers().await))
            }
            Capability::Consoles => json(serde_json::to_value(self.converters().await)),
            Capability::Projects => json(serde_json::to_value(self.projects().await)),
            // An inbox is its person's, never an app's (ADR 26).
            Capability::Messages => Err(apps::AppError::Refused(AppRefusal::new(
                AppRefusalKind::Forbidden,
                "a person's messages are never given to an app",
            ))),
            _ => Err(apps::AppError::Refused(AppRefusal::new(
                AppRefusalKind::NotFound,
                "this build has no such capability",
            ))),
        }
    }

    /// The machine pool's use cases, when `[pool] enabled = true`. Without
    /// it, the pool's routes say the pool is off.
    #[must_use]
    pub fn with_pool(mut self, pool: Arc<pool::Pool>) -> Service {
        self.pool = Some(pool);
        self
    }

    /// The machine pool, when it is on.
    #[must_use]
    pub fn pool(&self) -> Option<&Arc<pool::Pool>> {
        self.pool.as_ref()
    }

    /// The communications layer, built for `[comms] enabled = true`.
    pub fn with_comms(mut self, comms: Arc<comms::Comms>) -> Service {
        self.comms = Some(comms);
        self
    }

    /// Updates (ADR 34), when `[updates]` is on.
    #[must_use]
    pub fn with_updates(mut self, updates: Arc<updates::Updates>) -> Service {
        self.updates = Some(updates);
        self
    }

    /// What measures the network the server is on (ADR 94).
    #[must_use]
    pub fn with_detector(mut self, detector: Arc<detect::Detector>) -> Service {
        self.detector = Some(detector);
        self
    }

    /// What the network measured of itself; nothing, and off, without a
    /// detector.
    pub async fn detected(&self) -> detect::Detected {
        match &self.detector {
            Some(detector) => detector.detected().await,
            None => detect::Detected::default(),
        }
    }

    /// Updates, when they are on.
    #[must_use]
    pub fn updates(&self) -> Option<&Arc<updates::Updates>> {
        self.updates.as_ref()
    }

    /// What tells whether the lab is ready for an update: firing critical
    /// alerts and workloads of the item's scope that are not rolled out.
    #[must_use]
    pub fn lab_health(&self) -> Arc<dyn updates::LabHealth> {
        Arc::new(updates::ProvidersLab::new(
            self.providers.clone(),
            self.limit,
        ))
    }

    /// The communications layer, when it is on.
    #[must_use]
    pub fn comms(&self) -> Option<&Arc<comms::Comms>> {
        self.comms.as_ref()
    }

    /// The services built from `[[services]]`, for the service map and the
    /// health history.
    pub fn with_services(mut self, services: Vec<ServiceInfo>) -> Service {
        self.services = services;
        self
    }

    /// The AI agents declared in `[[agents]]`, probed like apps.
    pub fn with_agents(mut self, agents: Vec<AgentEntry>) -> Service {
        self.declared_agents = agents;
        self
    }

    /// The `[network]` section: DNS servers and names to compare.
    pub fn with_network(mut self, network: NetworkConfig) -> Service {
        self.network = network;
        self
    }

    /// The ports and network health checks declared in `[networking]`.
    #[must_use]
    pub fn with_networking(mut self, networking: NetworkingConfig) -> Service {
        self.networking = networking;
        self
    }

    /// The state store that keeps the built-in speed test history.
    #[must_use]
    pub fn with_state(mut self, state: Arc<dyn StateStore>) -> Service {
        self.state_store = Some(state);
        self
    }

    /// The handle shared with the background speed test worker.
    #[must_use]
    pub fn with_speedtest_handle(mut self, handle: Arc<speedtest::SpeedTestHandle>) -> Service {
        self.speedtest_handle = handle;
        self
    }

    /// Which actions are switched on (`[actions]`).
    pub fn with_actions(mut self, actions: Actions) -> Service {
        self.actions = actions;
        self
    }

    /// How many actions one caller may ask for in a window; the default is
    /// [`ActionLimit::default`].
    pub fn with_action_limit(mut self, limit: ActionLimit) -> Service {
        self.action_limit = limit;
        self
    }

    /// Where actions are recorded. Without it, every action is refused.
    pub fn with_audit(mut self, audit: Arc<dyn AuditLog>) -> Service {
        // Events written while an operation of the catalog runs carry its id.
        self.audit_log = Some(actions::tagged(audit));
        self
    }

    /// Where the health of every service is sampled, and for how long the
    /// samples are kept. `None` keeps no history.
    pub fn with_history(
        mut self,
        history: Arc<dyn HealthHistory>,
        retention: Option<Duration>,
    ) -> Service {
        self.health_history = Some(history);
        self.retention = retention;
        self
    }

    /// Where a day and a month of a few numbers are kept (ADR 88): what each
    /// sample read of them, while a history is kept at all
    /// ([`Service::with_history`]). [`Service::measures_at`] reads them.
    pub fn with_measures(
        mut self,
        measures: Arc<dyn paapeos_core::ports::MeasureHistory>,
    ) -> Service {
        self.measures = Some(measures);
        self
    }

    /// Whether `caller` may restart workloads of `scope` in `source`: an
    /// operator or whom a rule grants its actions (ADR 49), a scope allowed
    /// for that source in `[actions]`, and a service that can restart its
    /// workloads.
    pub fn may_restart(&self, caller: Option<&Principal>, source: &str, scope: &str) -> bool {
        caller.is_some_and(|caller| {
            self.may_act_on(caller, source, Some(Capability::Cluster)) == Decision::Allowed
        }) && self.control_of(source).is_some()
            && self.audit_log.is_some()
            && self.actions.may_restart_in(source, scope)
    }

    /// `workload`, with the source filled in when it names none and one
    /// service can restart workloads: what a client of one source at a time
    /// (before ADR 24) sends. When the caller acts on none, the only one
    /// there is, if they see its workloads: a refusal then names it.
    #[must_use]
    pub fn with_source(&self, mut workload: WorkloadRef) -> WorkloadRef {
        if workload.source.is_empty() {
            let sees = |id: &str| self.providers.cluster.iter().any(|one| one.source == id);
            let source = match (
                self.providers.control.as_slice(),
                self.whole().providers.control.as_slice(),
            ) {
                ([one], _) => Some(&one.source),
                ([], [one]) if sees(&one.source) => Some(&one.source),
                _ => None,
            };
            if let Some(source) = source {
                workload.source.clone_from(source);
            }
        }
        workload
    }

    /// What restarts the workloads of `source`, if it can.
    fn control_of(
        &self,
        source: &str,
    ) -> Option<&Sourced<dyn paapeos_core::ports::WorkloadControl>> {
        self.providers.control.iter().find(|c| c.source == source)
    }

    /// Why `actor` may not restart `workload` now, if they may not: the
    /// checks [`Service::restart`] makes before anything changes, in its
    /// order, with the kind of error and what is missing.
    pub fn restart_refusal(
        &self,
        actor: &Principal,
        kind: WorkloadKind,
        workload: &WorkloadRef,
    ) -> Option<paapeos_core::api::actions::ErrorBody> {
        use paapeos_core::api::actions::{ErrorBody, ErrorKind};
        let decision = self.may_act_on(actor, &workload.source, Some(Capability::Cluster));
        if decision == Decision::ByRole {
            Some(
                ErrorBody::new(
                    ErrorKind::Forbidden,
                    "only an operator may restart workloads",
                )
                .needs("role operator"),
            )
        } else if decision == Decision::ByRule {
            Some(
                ErrorBody::new(ErrorKind::Forbidden, access::only_shown(&workload.source))
                    .needs("[access]"),
            )
        } else if !WorkloadKind::ALL.contains(&kind) {
            Some(
                ErrorBody::new(
                    ErrorKind::Invalid,
                    format!("{kind} is not a kind of workload that can be restarted"),
                )
                .needs("kind"),
            )
        } else if self.providers.control.is_empty() {
            Some(
                ErrorBody::new(
                    ErrorKind::NotConfigured,
                    "no configured service can restart workloads",
                )
                .needs("a service that can restart workloads"),
            )
        } else if workload.source.is_empty() {
            Some(
                ErrorBody::new(
                    ErrorKind::Invalid,
                    "say which source the workload is in: several services can restart workloads",
                )
                .needs("source"),
            )
        } else if !workload.is_valid() {
            Some(
                ErrorBody::new(
                    ErrorKind::Invalid,
                    "the source, the scope or the name is not a valid name",
                )
                .needs("scope"),
            )
        } else if !self
            .actions
            .may_restart_in(&workload.source, &workload.scope)
        {
            Some(
                ErrorBody::new(
                    ErrorKind::Forbidden,
                    format!(
                        "restarting workloads of \"{}\" in \"{}\" is not allowed: add it to [actions.allowed_scopes] {} (restart_namespaces is the older key)",
                        workload.scope, workload.source, workload.source
                    ),
                )
                .needs("[actions.allowed_scopes]"),
            )
        } else if self.control_of(&workload.source).is_none() {
            Some(
                ErrorBody::new(
                    ErrorKind::NotConfigured,
                    format!(
                        "the service \"{}\" cannot restart workloads",
                        workload.source
                    ),
                )
                .needs("a service that can restart workloads"),
            )
        } else {
            None
        }
    }

    /// Restarts a workload for `actor`, one replica at a time.
    ///
    /// Every call is audited: a refusal as one event; an attempt as a
    /// `requested` event written before anything changes, then the result.
    /// The returned event is the last one written; its outcome says whether
    /// the restart was refused, failed or requested from the cluster.
    ///
    /// A refusal is not an error: it comes back as an event whose outcome is
    /// [`AuditOutcome::Refused`], with the reason.
    ///
    /// Each caller may try [`ActionLimit::burst`] times per window, refusals
    /// included. The first attempt over the limit is recorded as a refusal;
    /// the next ones in the same window are turned away unrecorded.
    ///
    /// # Errors
    ///
    /// [`ActionError::TooMany`] when the caller is over its [`ActionLimit`].
    /// [`ActionError::NotAudited`] when no audit log is configured, or an
    /// event cannot be written. If the `requested` event cannot be written,
    /// nothing was done; if only the result cannot, the message says what
    /// happened.
    pub async fn restart(
        &self,
        actor: &Principal,
        kind: WorkloadKind,
        mut workload: WorkloadRef,
    ) -> Result<AuditEvent, ActionError> {
        workload = self.with_source(workload);
        let Some(audit) = &self.audit_log else {
            return Err(ActionError::NotAudited(
                "no audit log is configured, so no action is carried out".to_string(),
            ));
        };
        let mut target = format!("{kind} {workload}");
        if target.len() > TARGET_LIMIT {
            let mut end = TARGET_LIMIT;
            while !target.is_char_boundary(end) {
                end -= 1;
            }
            target.truncate(end);
        }
        let event = |outcome| AuditEvent {
            id: String::new(),
            via: None,
            reason: None,
            at: time::rfc3339(time::now_unix()),
            actor: actor.name.clone(),
            action: RESTART_ACTION.to_string(),
            target: target.clone(),
            outcome,
            operation: None,
        };
        match self
            .throttle
            .admit(&actor.name, self.action_limit, Instant::now())
        {
            Admission::Allowed => {}
            Admission::FirstOver(retry_after) => {
                let refused = event(AuditOutcome::Refused(format!(
                    "more than {} actions in {} s: further attempts in this window are refused without being recorded",
                    self.action_limit.burst,
                    self.action_limit.window.as_secs()
                )));
                audit.record(refused.clone()).await.map_err(|error| {
                    ActionError::NotAudited(format!("the refusal could not be recorded: {error}"))
                })?;
                self.ran(&refused).await;
                return Err(ActionError::TooMany { retry_after });
            }
            Admission::Over(retry_after) => return Err(ActionError::TooMany { retry_after }),
        }
        let refusal = self
            .restart_refusal(actor, kind, &workload)
            .map(|refusal| refusal.message);
        let control = match (refusal, self.control_of(&workload.source)) {
            (None, Some(control)) => control,
            (refusal, _) => {
                let refused = event(AuditOutcome::Refused(refusal.unwrap_or_default()));
                audit.record(refused.clone()).await.map_err(|error| {
                    ActionError::NotAudited(format!("the refusal could not be recorded: {error}"))
                })?;
                self.ran(&refused).await;
                return Ok(refused);
            }
        };
        audit
            .record(event(AuditOutcome::Requested))
            .await
            .map_err(|error| {
                ActionError::NotAudited(format!(
                    "the request could not be recorded, so nothing was done: {error}"
                ))
            })?;
        let outcome = match tokio::time::timeout(self.limit, control.restart(kind, &workload)).await
        {
            Ok(Ok(())) => AuditOutcome::Succeeded,
            Ok(Err(error)) => AuditOutcome::Failed(error.to_string()),
            Err(_) => AuditOutcome::Failed("timed out".to_string()),
        };
        if outcome == AuditOutcome::Succeeded {
            // The next page shows the workload being replaced, not a copy
            // from before the restart.
            self.caches.infra.clear();
            self.caches.overview.clear();
            self.agents_cache.clear();
        }
        let done = event(outcome);
        audit.record(done.clone()).await.map_err(|error| {
            ActionError::NotAudited(format!(
                "the restart {} but its result could not be recorded: {error}",
                done.outcome.slug()
            ))
        })?;
        self.ran(&done).await;
        Ok(done)
    }

    /// The last `limit` audited actions, newest first.
    pub async fn audit(&self, limit: usize) -> Section<Vec<AuditEvent>> {
        let all = paapeos_core::model::AuditFilter::default();
        self.audit_query(&all, limit, |event| event).await
    }

    /// The newest `limit` events `filter` lets through, newest first, each
    /// as `told` tells it (see [`audit::query`]). A front end asks
    /// [`audit_for`](Self::audit_for), which knows who reads.
    pub(crate) async fn audit_query(
        &self,
        filter: &paapeos_core::model::AuditFilter,
        limit: usize,
        told: impl Fn(AuditEvent) -> AuditEvent,
    ) -> Section<Vec<AuditEvent>> {
        section(
            self.audit_log
                .as_ref()
                .map(|log| audit::query(log.as_ref(), filter, limit, told)),
            self.limit,
        )
        .await
    }

    /// The last `limit` health samples of the service `id`, newest first.
    /// `None` when no service has that id.
    pub async fn history(&self, id: &str, limit: usize) -> Option<Section<Vec<HealthSample>>> {
        if !self.services.iter().any(|service| service.id == id) {
            return None;
        }
        let history = self
            .health_history
            .as_ref()
            .filter(|_| self.retention.is_some());
        Some(
            section(
                history.map(|history| history.history(id, limit)),
                self.limit,
            )
            .await,
        )
    }

    /// Since when the service `id`, which is down, has been so, in seconds
    /// since 1970; `None` when the history kept does not say.
    pub async fn stopped_since(&self, id: &str) -> Option<u64> {
        let samples = self.history(id, DAY_SAMPLES).await?;
        HealthSample::stopped_since(samples.ready()?)
    }

    /// The kind of program the service `id` is: the adapter that reads it.
    fn program_of(&self, id: &str) -> Option<String> {
        let service = self.services.iter().find(|service| service.id == id)?;
        Some(service.adapter.clone())
    }

    /// What is kept of the vault's health over the last day.
    async fn vault_kept(&self) -> screens::vault::Kept {
        let id = self.providers.vault.as_ref().map(|vault| &vault.source);
        let samples = match id {
            Some(id) => self.history(id, DAY_SAMPLES).await,
            None => None,
        };
        let samples = samples.and_then(|samples| samples.ready().cloned());
        screens::vault::Kept::of(
            time::now_unix(),
            id.and_then(|id| self.program_of(id)),
            &samples.unwrap_or_default(),
        )
    }

    /// Takes one health sample of every service at `unix` seconds and drops
    /// the samples older than the retention. Returns how many were taken.
    ///
    /// Without a history or a retention it keeps nothing and returns 0.
    /// With an event bus ([`Service::with_notifier`]) it also reads what needs
    /// attention, and publishes what changed since it was last told, once
    /// enough samples agree ([`Service::with_confirmation`]). The numbers
    /// that reading holds are kept too ([`Service::with_measures`]).
    ///
    /// # Errors
    ///
    /// The [`ProviderError`] of the history store when the samples cannot be
    /// written or the old ones cannot be dropped.
    pub async fn sample_health(&self, unix: u64) -> ProviderResult<usize> {
        let history = self.health_history.as_ref().zip(self.retention);
        if history.is_none() && self.events.is_none() {
            return Ok(0);
        }
        let services = self
            .services_cache
            .get_at(SAMPLE_AGE, || self.probe_services());
        let ((at, statuses), looked) = if self.events.is_some() {
            let overview = self
                .caches
                .overview
                .get_at(SAMPLE_AGE, || self.load_overview());
            let (services, (_, looked)) = tokio::join!(services, overview);
            (services, Some(looked))
        } else {
            (services.await, None)
        };
        let samples: Vec<(String, Health)> = statuses
            .into_iter()
            .map(|status| (status.service.id, status.health))
            .collect();
        self.publish_changes(at, &samples).await;
        if let Some(looked) = &looked {
            self.publish_attention(looked, &samples).await;
        }
        let Some((history, retention)) = history else {
            return Ok(0);
        };
        let checks: Vec<Check> = match looked.as_ref().map(|looked| &looked.monitoring.checks) {
            Some(Section::Ready(checks)) => checks.clone(),
            Some(_) => Vec::new(),
            None => {
                let (checks, _) = joined(&self.providers.checks, "checks", self.limit, |source| {
                    source.checks()
                })
                .await;
                checks.ready().cloned().unwrap_or_default()
            }
        };
        let mut recorded = samples.clone();
        for check in &checks {
            let health = if check.old(unix).is_some() {
                Health::Unknown
            } else if check.healthy {
                Health::Up
            } else {
                Health::Down
            };
            recorded.push((
                screens::history::check_history_id(&check.group, &check.name),
                health,
            ));
        }
        history.record(unix, &recorded).await?;
        history
            .prune(unix.saturating_sub(retention.as_secs()))
            .await?;
        // Only what the reading above already holds: nothing is asked here.
        if let (Some(measures), Some(looked)) = (&self.measures, &looked) {
            measures.record(&looked.measured, unix).await?;
            measures.forget_older(unix).await?;
        }
        Ok(samples.len())
    }

    /// Publishes every service whose health, read at `at`, is confirmed to
    /// differ from what was last told.
    async fn publish_changes(&self, at: Instant, samples: &[(String, Health)]) {
        let on_purpose = self.services_on_purpose(time::now_unix()).await;
        let mut confirm = self.confirm.lock().await;
        if self.recall(&mut confirm).await {
            confirm.set_aside(on_purpose);
            let tellings = confirm.health(at, samples);
            self.tell(&mut confirm, tellings).await;
        }
    }

    /// Publishes what is confirmed to need attention, or to be over. The
    /// outage of a service whose health is sampled is told as that, once;
    /// but a data source that refuses while `samples` say that its service
    /// is up is told as the source: its health tells nobody.
    async fn publish_attention(&self, looked: &attention::Looked, samples: &[(String, Health)]) {
        let sampled = |id: &String| {
            let service = self.services.iter().find(|service| &service.id == id);
            service.is_some_and(|service| self.is_sampled(service))
        };
        let up = |id: &String| {
            let mut samples = samples.iter();
            samples.any(|(sample, health)| sample == id && *health == Health::Up)
        };
        let mut found = looked.found.as_ref().clone();
        for one in &mut found {
            let source = |item: &Attention| item.kind == AttentionKind::Provider;
            let refuses = one.item.as_ref().is_some_and(source);
            let told_as_health = |id: &String| sampled(id) && !(refuses && up(id));
            if one.outage_of.as_ref().is_some_and(told_as_health) {
                one.item = None;
            }
        }
        let mut confirm = self.confirm.lock().await;
        if self.recall(&mut confirm).await {
            let tellings = confirm.attention(&looked.parts, &found);
            self.tell(&mut confirm, tellings).await;
        }
    }

    /// Reads what was told before the start, once; `false` while the store
    /// cannot say, and then nothing is compared with it.
    async fn recall(&self, confirm: &mut events::confirm::Confirm) -> bool {
        use events::confirm::{Told, TOLD};
        if confirm.restored() {
            return true;
        }
        let Some(store) = &self.state_store else {
            return false;
        };
        let read = async {
            let mut told = HashMap::new();
            for key in store.keys(TOLD).await? {
                let bytes = store.get(&key).await?.unwrap_or_default();
                // One this build cannot read is as if it was never told.
                if let Ok(one) = serde_json::from_slice::<Told>(&bytes) {
                    told.insert(key[TOLD.len()..].to_string(), one);
                }
            }
            ProviderResult::Ok(told)
        };
        match read.await {
            Ok(told) => {
                confirm.restore(told);
                true
            }
            Err(error) => {
                tracing::warn!(%error, "what was told before the start cannot be read, so no change is told yet");
                false
            }
        }
    }

    /// Publishes each telling, then remembers it as told. One that cannot be
    /// published is not settled: the next sample tells it.
    async fn tell(
        &self,
        confirm: &mut events::confirm::Confirm,
        tellings: Vec<events::confirm::Telling>,
    ) {
        use events::confirm::TOLD;
        for telling in tellings {
            if let (Some(event), Some(events)) = (&telling.event, &self.events) {
                if events.publish(event.clone()).await.is_err() {
                    continue;
                }
            }
            if let (true, Some(store)) = (confirm.remembers(), &self.state_store) {
                let key = format!("{TOLD}{}", telling.subject);
                let kept = match telling.told.as_ref().map(serde_json::to_vec) {
                    Some(Ok(bytes)) => store.put(&key, bytes).await,
                    Some(Err(error)) => Err(ProviderError::Invalid(error.to_string())),
                    None => store.delete(&key).await,
                };
                if let Err(error) = kept {
                    tracing::warn!(%error, "what was told could not be kept: a restart may tell it again");
                }
            }
            confirm.settle(telling);
        }
    }

    /// The overview module, reused for a few seconds so that every reader shares one load.
    pub async fn overview(&self) -> Overview {
        let (read, looked) = self.overview_looked().await;
        Overview {
            read,
            ..looked.overview
        }
    }

    async fn overview_looked(&self) -> (Option<ReadAt>, attention::Looked) {
        self.caches.overview.read(|| self.load_overview()).await
    }

    async fn load_overview(&self) -> attention::Looked {
        let p = &self.providers;
        let limit = self.limit;
        let (
            machines,
            nodes,
            alerts,
            checks,
            (apps_at, probed),
            (agents_at, agents),
            (dns_at, dns),
            jobs,
            pools,
            disks,
            (workloads_at, workloads, workload_parts),
            (issuers_at, issuers),
            (sign_ins_at, sign_ins),
            pool_agents,
        ) = tokio::join!(
            asked(&p.machines, limit, |m| m.machines()),
            asked(&p.cluster, limit, |c| c.nodes()),
            asked(&p.alerts, limit, |a| a.alerts()),
            asked(&p.checks, limit, |c| c.checks()),
            self.apps_cache.get_at(PROBE_TTL, || self.probe_apps()),
            self.agents_cache.get_at(PROBE_TTL, || self.load_agents()),
            self.dns_cache.get_at(DNS_TTL, || self.compare_dns()),
            asked(&p.cluster, limit, |c| c.jobs()),
            asked(&p.machines, limit, |m| m.pools()),
            asked(&p.machines, limit, |m| m.disks()),
            self.unhealthy_workloads(),
            self.issuers_at(),
            self.sign_ins_at(),
            self.pool_agents(),
        );
        let (at, now) = (Instant::now(), time::now_unix());
        let (mut joined_machines, mut sources) = join("machines", machines.clone());
        told_once::machines(&mut joined_machines);
        let (joined_nodes, from_nodes) = join("nodes", nodes.clone());
        let kept = self.kept_of(&joined_machines).await;
        let agent_pairs: Vec<(String, paapeos_core::pool::Connectivity)> = pool_agents
            .iter()
            .map(|agent| (agent.name.clone(), agent.connectivity))
            .collect();
        let known_machines = crate::screens::machines::gather(
            joined_machines.ready().map_or(&[], Vec::as_slice),
            joined_nodes.ready().map_or(&[], Vec::as_slice),
            &pool_agents,
            &kept,
        );
        let apps = probed.apps;
        let disks = self.with_counts(disks, now).await;
        let marks = self.marks(now).await;
        let discoverer = match p.cluster.as_slice() {
            [only] => Some(only.source.as_str()),
            _ => None,
        };
        let ruled = |name: &str| {
            let link = paapeos_core::access::Resource::Link(name);
            self.access.rule(&link).is_some()
        };

        let (joined_checks, from_checks) = join("checks", checks.clone());
        let known = alerts::Known {
            services: &self.services,
            machines: joined_machines.ready().map_or(&[], Vec::as_slice),
            checks: joined_checks.ready().map_or(&[], Vec::as_slice),
            apps: apps.ready().map_or(&[], Vec::as_slice),
        };
        let mut list = attention::List::new(&self.services).knowing(known);
        let alerts = alerts::told(alerts, &known);
        let plain = alerts::plain(&alerts);
        let lost = self.alerts.read(&plain, now);
        let (mut joined_alerts, from_alerts) = join("alerts", plain);
        told_once::alerts(&mut joined_alerts);
        let mut watched = from_alerts.clone();
        watched.extend(from_checks.iter().cloned());
        sources.extend(from_alerts);
        sources.extend(from_checks);
        sources.extend(from_nodes);
        sources.extend(join("jobs", jobs.clone()).1);
        sources.extend(join("pools", pools.clone()).1);
        sources.extend(join("disks", disks.clone()).1);

        list.failed_part(
            "machines",
            joined_machines.error(),
            Module::Infra,
            &machines,
        );
        list.failed_part("alerts", joined_alerts.error(), Module::Monitoring, &alerts);
        list.failed_part("checks", joined_checks.error(), Module::Monitoring, &checks);
        list.failed_apps(&apps, p.cluster.iter().map(|one| one.source.as_str()));
        list.alerts(&alerts, at);
        list.lost(&lost);
        list.machines_with(
            &machines,
            joined_nodes.ready().map_or(&[], Vec::as_slice),
            &agent_pairs,
            at,
        );
        list.checks(&checks, now, at);
        list.apps(&apps, probed.discovered, discoverer, apps_at, ruled);
        list.partial_failures(&sources, |part| match part {
            "alerts" | "checks" => Module::Monitoring,
            "pools" | "disks" => Module::Storage,
            _ => Module::Infra,
        });
        list.failing_sources(&sources, at);
        list.workloads(workloads, workload_parts, workloads_at);
        list.agents(&agents, agents_at);
        list.dns(&dns, dns_at);
        list.jobs(&jobs, at);
        list.pools(&pools, &machines, at);
        list.disks(&disks, &machines, now, at);
        list.certificates(&issuers, now, issuers_at);
        list.sign_ins(
            &self.shown_sign_ins(&sign_ins),
            sign_ins.sources,
            sign_ins_at,
        );
        let measured = attention::measured(&machines, &pools, &disks, &checks);
        let attention::List {
            items: mut attention,
            mut found,
            parts,
            ..
        } = list;
        // One service has one name, whichever its check, alert or app called
        // it; the other names stay listed as its symptoms.
        for item in &mut attention {
            let Some(id) = item.id.strip_prefix("service:") else {
                continue;
            };
            let Some(service) = self.services.iter().find(|service| service.id == id) else {
                continue;
            };
            if service.name.is_empty() || service.name == item.title {
                continue;
            }
            let old = std::mem::replace(&mut item.title, service.name.clone());
            if !old.is_empty() && !item.symptoms.contains(&old) {
                item.symptoms.push(old);
            }
        }
        let whole = sources.iter().all(|one| one.section.failure().is_none());
        self.marks_seen(&attention, whole, now).await;
        // What was stopped on purpose is shown apart and told to nobody; what
        // was told of it before stays as it was told, until it is over.
        attention.retain(|item| !on_purpose::is_on(&marks, item));
        for one in &mut found {
            if one
                .item
                .as_ref()
                .is_some_and(|item| on_purpose::is_on(&marks, item))
            {
                one.item = None;
            }
        }
        told_once::attention(&mut attention);
        let mut homes: Vec<(String, String)> = Vec::new();
        let clues = self.last_whereabouts();
        let machines = joined_machines.ready().map_or(&[][..], Vec::as_slice);
        for service in &self.services {
            let machine = service
                .runs_on
                .as_deref()
                .filter(|word| {
                    machines.iter().any(|machine| {
                        machine.name.eq_ignore_ascii_case(word)
                            || machine.instance.eq_ignore_ascii_case(word)
                    })
                })
                .map(str::to_string)
                .or_else(|| {
                    let door = self.door_of_service(&service.id);
                    clues.service(service, door).machines.into_iter().next()
                })
                .or_else(|| service.runs_on.clone());
            if let Some(machine) = machine {
                homes.push((format!("service:{}", service.id), machine.clone()));
                homes.push((service.id.clone(), machine.clone()));
                homes.push((service.name.clone(), machine));
            }
        }
        for app in apps.ready().into_iter().flatten() {
            let door = self.door_of_link(app);
            if let Some(machine) = clues.at(Some(&app.url), door).machines.into_iter().next() {
                homes.push((format!("service:{}", app.name), machine.clone()));
                homes.push((format!("app:{}", app.name), machine.clone()));
                homes.push((app.name.clone(), machine));
            }
        }
        let mut attention = paapeos_core::attention::group(attention, &homes);
        sort_by_severity(&mut attention);
        let health = attention
            .iter()
            .fold(Health::Up, |worst, item| worst.worst(item.severity));
        let mut monitoring = Monitoring {
            attention: attention.clone(),
            alerts: joined_alerts,
            checks: joined_checks.clone(),
            check_history: Vec::new(),
            sources: watched,
            not_known: lost
                .into_iter()
                .filter(|one| !marks.iter().any(|mark| mark.id == one.alert.id))
                .collect(),
            on_purpose: marks.clone(),
            read: None,
        };
        let checks = match joined_checks {
            Section::Ready(list) => Section::Ready(CheckSummary {
                healthy: list
                    .iter()
                    .filter(|check| check.healthy && check.old(now).is_none())
                    .count(),
                total: list.len(),
            }),
            Section::NotConfigured => Section::NotConfigured,
            Section::Failed(error) => Section::Failed(error),
        };
        if let Section::Ready(alerts) = &mut monitoring.alerts {
            alerts.retain(|alert| !marks.iter().any(|mark| mark.id == alert.id));
        }
        let overview_machines = match &joined_machines {
            Section::Failed(error) => Section::Failed(error.clone()),
            Section::NotConfigured if known_machines.is_empty() => Section::NotConfigured,
            _ => Section::Ready(
                known_machines
                    .iter()
                    .map(|known| {
                        let state = known.state();
                        let mut machine = known.monitor.clone().unwrap_or_else(|| Machine {
                            name: known.name.clone(),
                            instance: known.name.clone(),
                            up: false,
                            cpu_percent: None,
                            memory_percent: None,
                            memory_total_bytes: None,
                            root_avail_bytes: None,
                            root_size_bytes: None,
                        });
                        machine.up = state.health == Health::Up;
                        if state.unmeasured || state.health != Health::Up {
                            machine.cpu_percent = None;
                            machine.memory_percent = None;
                            machine.memory_total_bytes = None;
                            machine.root_avail_bytes = None;
                            machine.root_size_bytes = None;
                        }
                        machine
                    })
                    .collect(),
            ),
        };
        attention::Looked {
            overview: Overview {
                health,
                attention,
                checks,
                machines: overview_machines,
                apps,
                sources,
                on_purpose: marks,
                read: None,
            },
            monitoring,
            found: Arc::new(found),
            parts: Arc::new(parts),
            measured: Arc::new(measured),
            machines: known_machines,
        }
    }

    /// The apps and whether each answers, probed at most once every `PROBE_TTL`.
    pub async fn apps(&self) -> Section<Vec<App>> {
        let (apps, seen, clues) =
            tokio::join!(self.listed_apps(), self.sign_ins(), self.whereabouts());
        match apps {
            Section::Ready(apps) => {
                Section::Ready(self.marked(self.located_apps(apps, &clues), &seen))
            }
            other => other,
        }
    }

    /// The same apps without how their sign-in stands and where they run,
    /// which waits for the reverse proxies, the clusters and the applications'
    /// own addresses: for a page that has a deadline and marks them itself
    /// ([`Service::marked`], [`Service::located_apps`]).
    pub async fn listed_apps(&self) -> Section<Vec<App>> {
        self.apps_cache.get(|| self.probe_apps()).await.apps
    }

    /// The declared agents, each with its workload and whether its URL answers.
    pub async fn agents(&self) -> Section<Vec<Agent>> {
        self.agents_cache.get(|| self.load_agents()).await
    }

    async fn load_agents(&self) -> Section<Vec<Agent>> {
        if self.declared_agents.is_empty() {
            return Section::NotConfigured;
        }
        let wanted = self.declared_agents.iter().any(|a| a.workload.is_some());
        let workloads = if wanted {
            all_workloads(&self.providers, self.limit).await.0
        } else {
            Section::NotConfigured
        };
        let agents = self.declared_agents.iter().map(|entry| {
            let workloads = &workloads;
            async move {
                let workload = entry.workload.as_deref().and_then(|reference| {
                    find_workload(workloads.ready().map(Vec::as_slice), reference)
                });
                let from_workload = entry.workload.as_ref().map(|_| match workloads {
                    Section::Ready(_) if workload.is_none() && self.hides_workloads() => {
                        Health::Unknown
                    }
                    Section::Ready(_) => workload.as_ref().map_or(Health::Down, Workload::health),
                    _ => Health::Unknown,
                });
                let from_url = match (&entry.url, &self.providers.prober) {
                    (Some(url), Some(prober)) => Some(
                        tokio::time::timeout(self.limit, prober.probe(url))
                            .await
                            .unwrap_or(Health::Down),
                    ),
                    _ => None,
                };
                let health = match (from_workload, from_url) {
                    (Some(a), Some(b)) => a.worst(b),
                    (Some(only), None) | (None, Some(only)) => only,
                    (None, None) => Health::Unknown,
                };
                Agent {
                    name: entry.name.clone(),
                    role: entry.role.clone(),
                    url: entry.url.clone(),
                    workload_ref: entry.workload.clone(),
                    workload,
                    health,
                    checked_at: Some(time::rfc3339(time::now_unix())),
                }
            }
        });
        Section::Ready(bounded(agents, PARALLEL).await)
    }

    /// The networking module: runtime data is reused for a few seconds so
    /// that every reader shares one load and the probes are not repeated.
    pub async fn networking(&self) -> Networking {
        let cache = &self.caches.networking;
        let (read, networking) = cache.read(|| self.load_networking()).await;
        let networking = self.explained(networking).await;
        Networking { read, ..networking }
    }

    async fn load_networking(&self) -> Networking {
        let p = &self.providers;
        let bandwidth = join_all(p.bandwidth.iter().map(|provider| async move {
            NetSource {
                name: provider.name(),
                data: section(Some(provider.bandwidth()), self.limit).await,
            }
        }));
        let speed_tests = join_all(p.speed_tests.iter().map(|provider| async move {
            NetSource {
                name: provider.name(),
                data: section(Some(provider.speed_tests()), self.limit).await,
            }
        }));
        let (mut bandwidth, speed_tests) = tokio::join!(bandwidth, speed_tests);
        told_once::bandwidth(&mut bandwidth);
        let builtin_speedtest = self.builtin_speedtest().await;
        let limit = self.limit;
        let ports = match (&p.network_prober, self.networking.ports.is_empty()) {
            (Some(prober), false) => {
                let checks = self.networking.ports.clone().into_iter().map(|entry| {
                    let prober = Arc::clone(prober);
                    async move {
                        let outcome =
                            tokio::time::timeout(limit, prober.tcp(&entry.host, entry.port))
                                .await
                                .unwrap_or_else(|_| probe_timed_out());
                        PortStatus {
                            name: entry.name,
                            host: entry.host,
                            port: entry.port,
                            open: outcome.up,
                            latency_ms: outcome.latency_ms,
                            detail: outcome.detail,
                        }
                    }
                });
                Section::Ready(bounded(checks, PARALLEL).await)
            }
            _ => Section::NotConfigured,
        };
        let health = match (&p.network_prober, self.networking.health.is_empty()) {
            (Some(prober), false) => {
                let checks = self.networking.health.clone().into_iter().map(|entry| {
                    let prober = Arc::clone(prober);
                    async move {
                        let (target, outcome) = match (&entry.url, &entry.host, entry.port) {
                            (Some(url), _, _) => (
                                url.split('?').next().unwrap_or_default().to_string(),
                                tokio::time::timeout(limit, prober.http(url))
                                    .await
                                    .unwrap_or_else(|_| probe_timed_out()),
                            ),
                            (_, Some(host), Some(port)) => (
                                probe_target(host, port),
                                tokio::time::timeout(limit, prober.tcp(host, port))
                                    .await
                                    .unwrap_or_else(|_| probe_timed_out()),
                            ),
                            _ => return None,
                        };
                        Some(NetHealthStatus {
                            name: entry.name,
                            target,
                            up: outcome.up,
                            latency_ms: outcome.latency_ms,
                            detail: outcome.detail,
                        })
                    }
                });
                Section::Ready(
                    bounded(checks, PARALLEL)
                        .await
                        .into_iter()
                        .flatten()
                        .collect(),
                )
            }
            _ => Section::NotConfigured,
        };
        Networking {
            ports,
            health,
            bandwidth,
            speed_tests,
            builtin_speedtest,
            read: None,
        }
    }

    /// The network module, reused for a few seconds so that every reader shares one load.
    pub async fn network(&self) -> Network {
        let cache = &self.caches.network;
        let (read, network) = cache.read(|| self.load_network()).await;
        let network = self.explained(network).await;
        Network { read, ..network }
    }

    async fn load_network(&self) -> Network {
        let cluster = &self.providers.cluster;
        let ((load_balancers, mut sources), (ingresses, from_ingresses)) = tokio::join!(
            joined(cluster, "load_balancers", self.limit, |c| {
                c.load_balancers()
            }),
            self.load_ingresses(),
        );
        sources.extend(from_ingresses);
        let hosts = ingress_names(&ingresses);
        let dns = self.dns_cache.get(|| self.compare_dns_with(&hosts)).await;
        Network {
            dns,
            load_balancers,
            ingresses,
            sources,
            filters: self.filter_views().await,
            access: self.access_views().await,
            firewalls: self.firewall_views().await,
            read: None,
        }
    }

    /// The HTTP routes into the cluster, without the hosts this caller is not told.
    async fn load_ingresses(&self) -> (Section<Vec<IngressRoute>>, Vec<SourceOutcome>) {
        let cluster = &self.providers.cluster;
        joined(cluster, "ingresses", self.limit, |c| async move {
            let mut routes = c.ingresses().await?;
            routes.retain_mut(|route| self.tells_hosts(&mut route.hosts));
            Ok(routes)
        })
        .await
    }

    /// Asks every configured DNS server for every name that matters.
    async fn compare_dns(&self) -> Section<Dns> {
        if self.providers.dns.is_none() || self.network.resolvers.is_empty() {
            return Section::NotConfigured;
        }
        let (ingresses, _) = self.load_ingresses().await;
        let hosts = ingress_names(&ingresses);
        self.compare_dns_with(&hosts).await
    }

    /// Asks every configured DNS server for every name: the configured ones,
    /// the hosts of the ingress routes and the hosts of the apps.
    async fn compare_dns_with(&self, ingress_hosts: &[String]) -> Section<Dns> {
        let Some(client) = &self.providers.dns else {
            return Section::NotConfigured;
        };
        if self.network.resolvers.is_empty() {
            return Section::NotConfigured;
        }
        let mut names: Vec<String> = self.network.names.clone();
        names.extend(ingress_hosts.iter().cloned());
        if self.network.check_app_hosts {
            let apps = self.listed_apps().await;
            for app in apps.ready().into_iter().flatten() {
                names.extend(dns_name_of(&app.url));
            }
        }
        for name in &mut names {
            *name = name.trim_end_matches('.').to_ascii_lowercase();
        }
        names.sort_unstable();
        names.dedup();
        let resolvers = &self.network.resolvers;
        let lookups = names.iter().map(|name| async move {
            let answers = join_all(resolvers.iter().map(|resolver| async move {
                DnsAnswer {
                    resolver: resolver.name.clone(),
                    outcome: tokio::time::timeout(
                        self.limit,
                        client.lookup(&resolver.address, name),
                    )
                    .await
                    .unwrap_or_else(|_| DnsOutcome::Failed("timed out".to_string())),
                }
            }))
            .await;
            DnsName {
                name: name.clone(),
                health: name_health(&answers),
                answers,
            }
        });
        let names: Vec<DnsName> = bounded(lookups, PARALLEL).await;
        let resolvers = resolvers
            .iter()
            .enumerate()
            .map(|(index, resolver)| DnsResolver {
                name: resolver.name.clone(),
                address: resolver.address.clone(),
                health: resolver_health(names.iter().filter_map(|name| name.answers.get(index))),
            })
            .collect();
        Section::Ready(Dns { resolvers, names })
    }

    /// Declared apps first, then the ones providers discover, each probed once.
    async fn probe_apps(&self) -> Probed {
        let mut apps: Vec<App> = self
            .declared_apps
            .iter()
            .map(|entry| App {
                name: entry.name.clone(),
                url: entry.url.clone(),
                category: entry.category.clone(),
                source: AppSource::Declared,
                health: Health::Unknown,
                place: entry.place,
                sign_in: None,
                found: Default::default(),
                checked_at: None,
            })
            .collect();
        // Those this caller knows by name alone: asked at their address
        // like the others, and shown without it.
        let named = self.view.as_ref().map_or(&[][..], |view| &view.named);
        let opened = apps.len();
        apps.extend(named.iter().map(|entry| App {
            name: entry.name.clone(),
            url: entry.url.clone(),
            category: entry.category.clone(),
            source: AppSource::Declared,
            health: Health::Unknown,
            place: entry.place,
            sign_in: None,
            found: Default::default(),
            checked_at: None,
        }));
        let named = opened..apps.len();
        let (discovered, outcomes) = joined(&self.providers.cluster, "apps", self.limit, |c| {
            c.exposed_apps()
        })
        .await;
        let probed = |apps| Probed {
            apps,
            discovered: outcomes.iter().all(|one| one.section.ready().is_some()),
        };
        match discovered {
            Section::Ready(found) => {
                for app in found {
                    if self.withholds(&app.url) {
                        continue;
                    }
                    if !apps.iter().any(|known| same_address(&known.url, &app.url)) {
                        apps.push(app);
                    }
                }
            }
            Section::Failed(error) if apps.is_empty() => return probed(Section::Failed(error)),
            Section::NotConfigured if apps.is_empty() => return probed(Section::NotConfigured),
            _ => {}
        }
        if let Some(prober) = &self.providers.prober {
            let probes = apps.iter().map(|app| async move {
                tokio::time::timeout(self.limit, prober.probe(&app.url))
                    .await
                    .unwrap_or(Health::Down)
            });
            let results = bounded(probes, PARALLEL).await;
            let checked_at = time::rfc3339(time::now_unix());
            for (app, health) in apps.iter_mut().zip(results) {
                app.health = health;
                app.checked_at = Some(checked_at.clone());
            }
        }
        for app in &mut apps[named] {
            app.url.clear();
        }
        probed(Section::Ready(apps))
    }

    /// The infra module, reused for a few seconds so that every reader shares one load.
    pub async fn infra(&self) -> Infra {
        let cache = &self.caches.infra;
        let (read, infra) = cache.read(|| self.load_infra()).await;
        let infra = self.explained(infra).await;
        Infra { read, ..infra }
    }

    /// The infra module as read, before the history and the registry explain
    /// what failed, so that explaining does not read it again.
    pub(crate) async fn uncaused_infra(&self) -> Infra {
        let cache = &self.caches.infra;
        cache.read(|| self.load_infra()).await.1
    }

    async fn load_infra(&self) -> Infra {
        let p = &self.providers;
        let limit = self.limit;
        let (
            (mut machines, mut sources),
            (nodes, from_nodes),
            (workloads, from_workloads),
            (jobs, from_jobs),
        ) = tokio::join!(
            joined(&p.machines, "machines", limit, |m| m.machines()),
            joined(&p.cluster, "nodes", limit, |c| c.nodes()),
            all_workloads(p, limit),
            joined(&p.cluster, "jobs", limit, |c| c.jobs()),
        );
        told_once::machines(&mut machines);
        sources.extend(from_nodes);
        sources.extend(from_workloads);
        sources.extend(from_jobs);
        Infra {
            machines,
            nodes,
            workloads,
            jobs,
            sources,
            read: None,
        }
    }

    /// The storage module, reused for a few seconds so that every reader shares one load.
    pub async fn storage(&self) -> Storage {
        let cache = &self.caches.storage;
        let (read, storage) = cache.read(|| self.load_storage()).await;
        let storage = self.explained(storage).await;
        Storage { read, ..storage }
    }

    /// The storage module as read, before the history and the registry explain
    /// what failed, so that explaining does not read it again.
    pub(crate) async fn uncaused_storage(&self) -> Storage {
        let cache = &self.caches.storage;
        cache.read(|| self.load_storage()).await.1
    }

    async fn load_storage(&self) -> Storage {
        let p = &self.providers;
        let limit = self.limit;
        let now = time::now_unix();
        let (
            (mut filesystems, mut sources),
            (mut pools, from_pools),
            (mut disks, from_disks),
            (claims, from_claims),
            (volumes, from_volumes),
            cluster_jobs,
            machine_jobs,
        ) = tokio::join!(
            joined(&p.machines, "filesystems", limit, |m| m.filesystems()),
            joined(&p.machines, "pools", limit, |m| m.pools()),
            joined(&p.machines, "disks", limit, |m| m.disks()),
            joined(&p.cluster, "claims", limit, |c| c.claims()),
            joined(&p.volumes, "volumes", limit, |v| v.volumes()),
            asked(&p.cluster, limit, |c| c.jobs()),
            asked(&p.machines, limit, |m| m.jobs()),
        );
        let mut job_asks = cluster_jobs;
        job_asks.extend(machine_jobs);
        let (jobs, from_jobs) = join("jobs", job_asks);
        for more in [from_pools, from_disks, from_claims, from_volumes, from_jobs] {
            sources.extend(more);
        }
        told_once::filesystems(&mut filesystems);
        told_once::pools(&mut pools);
        told_once::disks(&mut disks);
        if let Section::Ready(disks) = &mut disks {
            let store = self.state_store.as_deref();
            self.sectors.mark(disks, store, now).await;
        }
        let backups = match jobs {
            Section::Ready(jobs) => {
                let mut machines: Vec<String> = Vec::new();
                for machine in filesystems
                    .ready()
                    .into_iter()
                    .flatten()
                    .map(|fs| fs.machine.as_str())
                    .chain(
                        pools
                            .ready()
                            .into_iter()
                            .flatten()
                            .map(|pool| pool.machine.as_str()),
                    )
                    .chain(
                        disks
                            .ready()
                            .into_iter()
                            .flatten()
                            .map(|disk| disk.machine.as_str()),
                    )
                {
                    if !machines
                        .iter()
                        .any(|known| known.eq_ignore_ascii_case(machine))
                    {
                        machines.push(machine.to_string());
                    }
                }
                Section::Ready(backups_of(&jobs, &machines))
            }
            Section::Failed(error) => Section::Failed(error),
            Section::NotConfigured => Section::NotConfigured,
        };
        Storage {
            filesystems,
            pools,
            disks,
            claims,
            volumes,
            backups,
            sources,
            read: None,
        }
    }

    /// The monitoring module: the alerts and the checks of the overview's own
    /// reading, so that what is over leaves both at once.
    pub async fn monitoring(&self) -> Monitoring {
        let cache = &self.caches.overview;
        let (read, looked) = cache.read(|| self.load_overview()).await;
        let monitoring = Monitoring {
            read: None,
            ..looked.monitoring
        };
        let mut monitoring = self.explained(monitoring).await;
        self.with_check_history(&mut monitoring).await;
        Monitoring { read, ..monitoring }
    }

    /// Reads the health kept over the last day of each check, oldest first.
    async fn with_check_history(&self, monitoring: &mut Monitoring) {
        let Some(history) = self
            .health_history
            .as_ref()
            .filter(|_| self.retention.is_some())
        else {
            return;
        };
        let Section::Ready(checks) = &monitoring.checks else {
            return;
        };
        let limit = self.limit;
        let reads = checks.iter().map(|check| {
            let history = history.clone();
            let group = check.group.clone();
            let name = check.name.clone();
            async move {
                let id = screens::history::check_history_id(&group, &name);
                let mut samples =
                    match tokio::time::timeout(limit, history.history(&id, DAY_SAMPLES)).await {
                        Ok(Ok(samples)) => samples,
                        Ok(Err(error)) => {
                            tracing::warn!(%error, "the health of a check cannot be read");
                            Vec::new()
                        }
                        Err(_) => Vec::new(),
                    };
                if samples.is_empty() {
                    return None;
                }
                samples.reverse();
                Some(CheckHistory {
                    group,
                    name,
                    samples,
                })
            }
        });
        monitoring.check_history = bounded(reads, PARALLEL)
            .await
            .into_iter()
            .flatten()
            .collect();
    }

    /// The disks of each source with since when their pending sectors are
    /// that many.
    async fn with_counts(
        &self,
        mut asked: attention::Asked<Vec<paapeos_core::model::Disk>>,
        now: u64,
    ) -> attention::Asked<Vec<paapeos_core::model::Disk>> {
        for (_, section) in &mut asked {
            if let Section::Ready(disks) = section {
                let store = self.state_store.as_deref();
                self.sectors.mark(disks, store, now).await;
            }
        }
        asked
    }

    /// The machine learning module, reused for a few seconds so that every reader shares one load.
    pub async fn machine_learning(&self) -> MachineLearning {
        let cache = &self.caches.machine_learning;
        let (read, models) = cache.read(|| self.load_machine_learning()).await;
        let models = self.explained(models).await;
        MachineLearning { read, ..models }
    }

    async fn load_machine_learning(&self) -> MachineLearning {
        let sources = join_all(self.providers.models.iter().map(|provider| async move {
            let (models, transfers) = tokio::join!(
                section(Some(provider.models()), self.limit),
                section(Some(provider.transfers()), self.limit),
            );
            ModelSource {
                name: provider.name(),
                url: provider.url(),
                models,
                transfers,
            }
        }))
        .await;
        MachineLearning {
            sources,
            read: None,
        }
    }

    /// Any module as a screen: generic blocks, in the reader's language,
    /// then what enabled installed apps place in the module's section.
    /// A reader not in the module's audience (ADR 22) gets a screen that
    /// says so, with none of the module's data: front ends ask
    /// [`Service::shows`] first.
    pub async fn screen(&self, module: Module, tx: &screens::Texts<'_>) -> Screen {
        if !self.shows(module, tx.caller) {
            return Screen {
                module,
                title: tx.t(&format!("nav.{}", module.slug())),
                blocks: vec![paapeos_core::presentation::ui::Block::Notice {
                    title: String::new(),
                    tone: paapeos_core::presentation::ui::Tone::Failed,
                    text: tx.t("audience.not_shown"),
                    detail: None,
                    code: None,
                }],
            };
        }
        let mut screen = self.module_screen(module, tx).await;
        let old = self
            .last_read(module)
            .and_then(|read| read.old(time::now_unix()));
        if let Some(age) = old {
            screens::say_age(tx, &mut screen, age);
        }
        if let Some(apps) = &self.apps {
            screen.blocks.extend(apps.module_blocks(module, tx).await);
            if module == Module::Overview {
                screen.blocks.extend(apps.request_blocks(tx).await);
            }
        }
        screen
    }

    /// When what the screen of `module` shows was read; `None` for one that
    /// is read as it is asked for.
    fn last_read(&self, module: Module) -> Option<ReadAt> {
        fn of<T: Clone>(cache: &Cached<T>) -> Option<ReadAt> {
            cache.peek_at(None).map(|(at, _)| cache.said(at))
        }
        match module {
            Module::Overview | Module::Monitoring => of(&self.caches.overview),
            Module::Apps => of(&self.apps_cache),
            Module::Agents => of(&self.agents_cache),
            Module::Services => of(&self.services_cache),
            Module::Infra => of(&self.caches.infra),
            Module::Storage => of(&self.caches.storage),
            Module::Network => of(&self.caches.network),
            Module::Networking => of(&self.caches.networking),
            Module::Media => of(&self.caches.media),
            Module::Code => of(&self.caches.code),
            Module::Ml => of(&self.caches.machine_learning),
            Module::Vault => of(&self.caches.vault),
            Module::Pool | Module::Security => None,
        }
    }

    /// Whether `caller` is in the audience of `module`'s screen (ADR 22).
    /// Anyone anonymous in open mode reads as a viewer.
    #[must_use]
    pub fn shows(&self, module: Module, caller: Option<&Principal>) -> bool {
        module.audience().admits(caller)
    }

    /// The screen of `module` from its own data, without installed apps.
    async fn module_screen(&self, module: Module, tx: &screens::Texts<'_>) -> Screen {
        match module {
            Module::Overview => {
                let (_, looked) = self.overview_looked().await;
                screens::overview_with(tx, &looked.overview, &looked.machines)
            }
            Module::Apps => screens::apps(tx, &self.apps().await),
            Module::Media => {
                let titles = self.has_titles(tx.asker);
                let home = async {
                    if titles {
                        self.media_home(tx.asker).await.ok()
                    } else {
                        None
                    }
                };
                let (media, followed, home) =
                    tokio::join!(self.media(), self.followed_by_source(tx), home);
                let shown = screens::media::Shown {
                    media: &media,
                    followed: &followed,
                    home: home.as_ref(),
                    titles,
                    requests: self.has_requests(tx.asker),
                };
                screens::media::media(tx, &shown)
            }
            Module::Code => match self
                .code_place(paapeos_core::shell::launcher::CodeTab::Projects, None, tx)
                .await
            {
                Some(screen) => screen,
                None => Screen {
                    module: Module::Code,
                    title: tx.t("code.tab.projects"),
                    blocks: vec![paapeos_core::presentation::ui::Block::Notice {
                        title: String::new(),
                        tone: paapeos_core::presentation::ui::Tone::Failed,
                        text: tx.t("audience.not_shown"),
                        detail: None,
                        code: None,
                    }],
                },
            },
            Module::Agents => screens::agents::agents(tx, &self.agents().await),
            Module::Infra => {
                let restartable = |workload: &Workload| self.restarts(tx.caller, workload);
                let (infra, agents) = tokio::join!(self.infra(), self.pool_agents());
                let kept = self.kept_of(&infra.machines).await;
                screens::infra_with(tx, &infra, &kept, &restartable, &agents)
            }
            Module::Storage => {
                let mut programs = self.registry().to_vec();
                for app in &self.declared_apps {
                    let known = programs.iter().any(|service| {
                        service.name.eq_ignore_ascii_case(&app.name)
                            || service.url.as_deref() == Some(app.url.as_str())
                    });
                    if !known {
                        programs.push(ServiceInfo {
                            id: app.name.to_lowercase().replace(' ', "-"),
                            name: app.name.clone(),
                            adapter: "web".into(),
                            capabilities: Vec::new(),
                            modules: Vec::new(),
                            url: Some(app.url.clone()),
                            url_is_page: true,
                            runs_on: None,
                            place: app.place,
                            health_url: None,
                        });
                    }
                }
                screens::storage_with(tx, &self.storage().await, &programs)
            }
            Module::Network => {
                let data = self.network().await;
                let mut screen = screens::network(tx, &data);
                // The buttons are on the rows of the filters.
                let acts = |id: &str| self.may_act_on_network(tx.caller, id, Capability::DnsFilter);
                let mut blocks =
                    screens::network::services_by(tx, &data.filters, &data.access, &acts);
                let alone = blocks.is_empty();
                blocks.extend(screens::network::firewall::blocks(
                    tx,
                    &data.firewalls,
                    paapeos_core::model::time::now_unix(),
                    alone,
                ));
                blocks.append(&mut screen.blocks);
                let again = paapeos_core::presentation::ui::Target::Network {
                    tab: paapeos_core::shell::launcher::NetworkTab::Addresses,
                };
                screen.blocks = tx.settle_failures(blocks, "network.off_what", again);
                screen
            }
            Module::Security => {
                let (view, ago) = self.security_shown().await;
                screens::security::overview_read(tx, &view, ago)
            }
            Module::Networking => screens::networking::screen(tx, &self.networking().await),
            Module::Monitoring => {
                let mut programs = self.registry().to_vec();
                for app in self.declared_apps.iter().filter(|app| {
                    matches!(
                        app.category.trim().to_lowercase().as_str(),
                        "monitoring" | "monitoreo" | "monitoramento"
                    )
                }) {
                    let url = app.url.trim_end_matches('/');
                    if let Some(known) = programs.iter_mut().find(|one| {
                        one.url.as_deref().map(|own| own.trim_end_matches('/')) == Some(url)
                    }) {
                        if known.capabilities.is_empty()
                            && !known.modules.contains(&Module::Monitoring)
                        {
                            known.modules.push(Module::Monitoring);
                        }
                    } else {
                        programs.push(ServiceInfo {
                            id: app.name.to_lowercase(),
                            name: app.name.clone(),
                            adapter: "web".into(),
                            capabilities: Vec::new(),
                            modules: vec![Module::Monitoring],
                            url: Some(app.url.clone()),
                            url_is_page: true,
                            runs_on: None,
                            place: app.place,
                            health_url: None,
                        });
                    }
                }
                screens::monitoring_with(tx, &self.monitoring().await, &programs)
            }
            Module::Ml => screens::models::machine_learning(tx, &self.machine_learning().await),
            Module::Vault => {
                let (vault, kept, services) =
                    tokio::join!(self.vault(), self.vault_kept(), self.services());
                screens::vault::vault(tx, &vault, &kept, &services)
            }
            Module::Pool => {
                let data = screens::pool::PoolOverview::load(
                    self.pool.as_deref(),
                    paapeos_core::model::time::now_unix(),
                )
                .await;
                screens::pool::overview(tx, &data)
            }
            Module::Services => {
                let services = self.services().await;
                let trends = self.trends(&services).await;
                let certificates = self.certificate_issuers().await;
                screens::services_with(
                    tx,
                    &services,
                    &trends,
                    &self.sign_ins().await,
                    &certificates,
                )
            }
        }
    }

    /// The registered services, as configured, without asking any of them.
    #[must_use]
    pub fn registry(&self) -> &[ServiceInfo] {
        &self.services
    }

    /// The health checks of `group` (every one when absent), for the list a
    /// count opens.
    pub async fn check_list_screen(&self, tx: &screens::Texts<'_>, group: Option<&str>) -> Screen {
        screens::checks_screen(tx, &self.monitoring().await, group)
    }

    /// The service map: every registered service, whether it answers, the
    /// machine it runs on and the address that opens it.
    pub async fn services(&self) -> Vec<ServiceStatus> {
        let (services, clues) = tokio::join!(self.listed_services(), self.whereabouts());
        self.located(services, &clues)
    }

    /// The same services without where they are, which waits for the clusters
    /// and the reverse proxies: for a page that has a deadline and tells it
    /// itself ([`Service::located`]).
    pub async fn listed_services(&self) -> Vec<ServiceStatus> {
        let mut services = self.services_cache.get(|| self.probe_services()).await;
        let on_purpose = self.services_on_purpose(time::now_unix()).await;
        for status in &mut services {
            status.on_purpose = on_purpose.contains(&status.service.id);
        }
        services
    }

    /// The latest health samples of each service, oldest first, for the
    /// sparklines of the service map. Empty when no history is kept.
    pub async fn trends(&self, services: &[ServiceStatus]) -> HashMap<String, Vec<Health>> {
        let Some(history) = self
            .health_history
            .as_ref()
            .filter(|_| self.retention.is_some())
        else {
            return HashMap::new();
        };
        let reads = services.iter().map(|status| async move {
            let id = status.service.id.clone();
            let samples =
                tokio::time::timeout(self.limit, history.history(&id, TREND_POINTS)).await;
            let mut healths: Vec<Health> = match samples {
                Ok(Ok(samples)) => samples.into_iter().map(|sample| sample.health).collect(),
                _ => Vec::new(),
            };
            healths.reverse();
            (id, healths)
        });
        bounded(reads, PARALLEL).await.into_iter().collect()
    }

    /// Whether somebody is asked how `service` is: a source of files, or a
    /// service with a health address and a prober to ask it.
    fn is_sampled(&self, service: &ServiceInfo) -> bool {
        let files = &self.providers.files;
        files.iter().any(|source| source.service == service.id)
            || (service.health_url.is_some() && self.providers.prober.is_some())
    }

    async fn probe_services(&self) -> Vec<ServiceStatus> {
        if let Some(read) = self.viewed_statuses() {
            return read.await;
        }
        let (checks, workloads) = tokio::join!(
            joined(&self.providers.checks, "checks", self.limit, |c| c.checks()),
            all_workloads(&self.providers, self.limit),
        );
        let checks = checks.0.ready().map_or(&[][..], Vec::as_slice);
        let workloads = workloads.0.ready().map_or(&[][..], Vec::as_slice);
        let now = time::now_unix();
        let probes = self.services.iter().map(|service| {
            let check = checks
                .iter()
                .filter_map(|check| Some((check_rank(&self.services, service, check)?, check)))
                .min_by_key(|(rank, _)| *rank)
                .map(|(_, check)| check);
            let workload = workloads
                .iter()
                .filter_map(|workload| {
                    Some((workload_rank(&self.services, service, workload)?, workload))
                })
                .min_by_key(|(rank, _)| *rank)
                .map(|(_, workload)| workload);
            async move {
                // A source of files answers when its root lists: it has no page
                // to ask for, whatever its address (`smb://`, or none).
                let files = self
                    .providers
                    .files
                    .iter()
                    .find(|source| source.service == service.id);
                let reading = match (files, &service.health_url, &self.providers.prober) {
                    (Some(source), _, _) => {
                        let root = paapeos_core::files::RelPath::root();
                        let listed = source.library.list(&root, 0, 1);
                        Some(match tokio::time::timeout(self.limit, listed).await {
                            Ok(Ok(_)) => Health::Up,
                            _ => Health::Down,
                        })
                    }
                    (None, Some(url), Some(prober)) => Some(
                        tokio::time::timeout(self.limit, prober.probe(url))
                            .await
                            .unwrap_or(Health::Down),
                    ),
                    _ => None,
                };
                let state = service_state(ServiceFacts {
                    reading,
                    check,
                    workload,
                    now,
                });
                let checked_at = if check.is_some() {
                    state.checked_at.clone()
                } else if reading.is_some() {
                    Some(time::rfc3339(now))
                } else {
                    None
                };
                ServiceStatus {
                    service: service.clone(),
                    health: state.health,
                    found: Default::default(),
                    checked_at,
                    on_purpose: false,
                }
            }
        });
        bounded(probes, PARALLEL).await
    }

    /// Every module at once, loaded concurrently: what the context for
    /// agents is written from.
    pub async fn snapshot(&self) -> Snapshot {
        let (
            overview,
            infra,
            storage,
            network,
            networking,
            monitoring,
            agents,
            media,
            code,
            vault,
            services,
        ) = tokio::join!(
            self.overview(),
            self.infra(),
            self.storage(),
            self.network(),
            self.networking(),
            self.monitoring(),
            self.agents(),
            self.media(),
            self.code(),
            self.vault(),
            self.services(),
        );
        Snapshot {
            overview,
            infra,
            storage,
            network,
            networking,
            monitoring,
            agents,
            media,
            code,
            vault,
            services,
        }
    }

    /// The code module, reused for a few seconds so that every reader shares one load.
    pub async fn code(&self) -> Code {
        let (read, code) = self.caches.code.read(|| self.load_code()).await;
        let code = self.explained(code).await;
        Code { read, ..code }
    }

    async fn load_code(&self) -> Code {
        let hosts = join_all(self.providers.code.iter().map(|provider| async move {
            CodeHost {
                name: provider.name(),
                program: self.program_of(&provider.source),
                repositories: section(Some(provider.repositories()), self.limit).await,
            }
        }))
        .await;
        Code { hosts, read: None }
    }

    /// The media module, reused for a few seconds so that every reader shares one load.
    pub async fn media(&self) -> Media {
        let (read, media) = self.caches.media.read(|| self.load_media()).await;
        let media = self.explained(media).await;
        Media { read, ..media }
    }

    async fn load_media(&self) -> Media {
        // Counting the items of every library takes several requests, and so
        // does naming the media of every request.
        let limit = self.limit * 2;
        let p = &self.providers;
        let servers = join_all(p.media.iter().map(|provider| async move {
            let (libraries, playing, catalog) = tokio::join!(
                section(Some(provider.libraries()), limit),
                section(Some(provider.playing()), limit),
                async {
                    let id = provider.catalog_id()?.to_owned();
                    let libraries = tokio::time::timeout(limit, provider.catalog_libraries());
                    Some(paapeos_core::media_catalog::CatalogSource {
                        id,
                        name: provider.name(),
                        libraries: libraries.await.ok()?.ok()?,
                        error: None,
                        plays_here: provider.plays_here(),
                    })
                },
            );
            MediaServer {
                name: provider.name(),
                libraries,
                playing,
                catalog,
            }
        }));
        let downloads = join_all(p.downloads.iter().map(|provider| async move {
            MediaSource {
                name: provider.name(),
                data: section(Some(provider.downloads()), limit).await,
            }
        }));
        let wanted = join_all(p.wanted.iter().map(|provider| async move {
            MediaSource {
                name: provider.name(),
                data: section(Some(provider.wanted()), limit).await,
            }
        }));
        let requests = join_all(p.requests.iter().map(|provider| async move {
            MediaSource {
                name: provider.name(),
                data: section(Some(provider.requests()), limit).await,
            }
        }));
        let indexers = join_all(p.indexers.iter().map(|provider| async move {
            MediaSource {
                name: provider.name(),
                data: section(Some(provider.indexers()), limit).await,
            }
        }));
        let subtitles = join_all(p.subtitles.iter().map(|provider| async move {
            MediaSource {
                name: provider.name(),
                data: section(Some(provider.subtitles()), limit).await,
            }
        }));
        let (servers, downloads, wanted, requests, indexers, subtitles) =
            tokio::join!(servers, downloads, wanted, requests, indexers, subtitles);
        Media {
            servers,
            downloads,
            wanted,
            requests,
            indexers,
            subtitles,
            read: None,
        }
    }

    /// The vault module, reused for a few seconds so that every reader shares one load.
    pub async fn vault(&self) -> Vault {
        let (read, vault) = self.caches.vault.read(|| self.load_vault()).await;
        Vault { read, ..vault }
    }

    async fn load_vault(&self) -> Vault {
        Vault {
            status: section(
                self.providers.vault.as_ref().map(|v| v.status()),
                self.limit,
            )
            .await,
            read: None,
        }
    }
}

fn probe_timed_out() -> ProbeOutcome {
    ProbeOutcome {
        up: false,
        latency_ms: None,
        detail: Some("timed out".to_string()),
    }
}

fn probe_target(host: &str, port: u16) -> String {
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

fn find_workload(workloads: Option<&[Workload]>, reference: &str) -> Option<Workload> {
    let (source, scope, name) = paapeos_core::config::agent_workload(reference)?;
    workloads?
        .iter()
        .find(|workload| {
            source.is_none_or(|source| workload.source == source)
                && workload.scope == scope
                && workload.name == name
        })
        .cloned()
}

/// The host names of the cluster's HTTP routes.
fn ingress_names(ingresses: &Section<Vec<IngressRoute>>) -> Vec<String> {
    ingresses
        .ready()
        .into_iter()
        .flatten()
        .flat_map(|route| route.hosts.iter().cloned())
        .filter(|host| !host.trim().is_empty())
        .collect()
}

/// The host of `url` when it is a name a DNS server can be asked about.
fn dns_name_of(url: &str) -> Option<String> {
    let rest = url.split_once("://").map(|(_, rest)| rest).unwrap_or(url);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    let authority = authority.rsplit('@').next().unwrap_or(authority);
    if authority.starts_with('[') {
        return None; // an IPv6 address
    }
    let host = authority.split(':').next().unwrap_or(authority);
    if host.is_empty() || !host.contains('.') || host.parse::<IpAddr>().is_ok() {
        return None;
    }
    Some(host.to_string())
}

/// A name is fine when every server knows it. Servers that disagree matter
/// only for private addresses: public names often rotate between addresses.
fn name_health(answers: &[DnsAnswer]) -> Health {
    let mut sets: Vec<&Vec<String>> = Vec::new();
    for answer in answers {
        match &answer.outcome {
            DnsOutcome::Addresses(addresses) => sets.push(addresses),
            DnsOutcome::NotFound | DnsOutcome::Failed(_) => return Health::Down,
        }
    }
    let Some(first) = sets.first() else {
        return Health::Unknown;
    };
    let disagree = sets.iter().any(|set| set != first);
    let private = sets.iter().any(|set| {
        set.iter()
            .any(|address| address.parse::<Ipv4Addr>().is_ok_and(|ip| ip.is_private()))
    });
    if disagree && private {
        Health::Degraded
    } else {
        Health::Up
    }
}

/// A server is down when it gave no usable answer for any name.
fn resolver_health<'a>(answers: impl Iterator<Item = &'a DnsAnswer>) -> Health {
    let mut asked = false;
    for answer in answers {
        asked = true;
        if !matches!(answer.outcome, DnsOutcome::Failed(_)) {
            return Health::Up;
        }
    }
    if asked {
        Health::Down
    } else {
        Health::Unknown
    }
}

fn sort_by_severity(items: &mut [Attention]) {
    items.sort_by_key(|item| match item.severity {
        Health::Down => 0,
        Health::Degraded => 1,
        Health::Unknown => 2,
        Health::Up => 3,
    });
}

fn same_address(a: &str, b: &str) -> bool {
    fn host(url: &str) -> &str {
        let rest = url.split_once("://").map(|(_, rest)| rest).unwrap_or(url);
        rest.split(['/', '?', '#']).next().unwrap_or(rest)
    }
    host(a).eq_ignore_ascii_case(host(b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use paapeos_core::model::{
        Check, ClusterNode, Disk, Filesystem, Jobs, Machine, Pool, Role, VaultStatus, VolumeClaim,
        WorkloadVerb,
    };
    use paapeos_core::ports::{
        AppProber, CheckProvider, ClusterProvider, DnsClient, MachineProvider, ProviderError,
        VaultProvider, WorkloadControl,
    };
    use paapeos_core::service::ServiceInfo;
    use paapeos_store::MemoryStore;

    #[tokio::test]
    async fn readers_share_one_load_and_get_the_old_value_while_it_runs() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let cache: Cached<usize> = Cached::new(Duration::from_millis(100));
        let loads = AtomicUsize::new(0);
        let load = || async {
            tokio::time::sleep(Duration::from_millis(30)).await;
            loads.fetch_add(1, Ordering::SeqCst) + 1
        };
        // Nothing yet: both wait for the same load.
        let (a, b) = tokio::join!(cache.get(load), cache.get(load));
        assert_eq!((a, b), (1, 1));
        assert_eq!(loads.load(Ordering::SeqCst), 1);
        // Expired: one reader loads, the other gets the old value at once.
        tokio::time::sleep(Duration::from_millis(120)).await;
        let (a, b) = tokio::join!(cache.get(load), cache.get(load));
        assert_eq!((a, b), (2, 1));
        cache.clear();
        assert!(cache.peek_at(None).is_none());
    }

    #[tokio::test]
    async fn a_load_that_began_before_it_was_forgotten_is_not_kept() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let cache: Cached<usize> = Cached::new(Duration::from_secs(60));
        let now = AtomicUsize::new(1);
        let load = || async {
            let seen = now.load(Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(60)).await;
            seen
        };
        let change = async {
            tokio::time::sleep(Duration::from_millis(20)).await;
            now.store(2, Ordering::SeqCst);
            cache.clear();
            // Whoever reads after the change is told of it, though the other
            // load is still under way.
            cache.get(load).await
        };
        let (before, after) = tokio::join!(cache.get(load), change);
        assert_eq!((before, after), (1, 2));
        assert_eq!(cache.get(load).await, 2);
    }

    #[tokio::test]
    async fn whoever_is_told_no_age_is_not_given_what_was_forgotten_meanwhile() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let cache: Cached<usize> = Cached::new(Duration::from_secs(60));
        let now = AtomicUsize::new(1);
        let load = || async {
            let seen = now.load(Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(60)).await;
            seen
        };
        let change = async {
            tokio::time::sleep(Duration::from_millis(20)).await;
            now.store(2, Ordering::SeqCst);
            cache.clear();
        };
        // The load under way began before the change: it is made again.
        let (given, ()) = tokio::join!(cache.get_fresh(load), change);
        assert_eq!(given, 2);
        assert_eq!(cache.get_fresh(load).await, 2);
    }

    #[tokio::test]
    async fn bounded_keeps_the_order_and_the_limit() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let running = AtomicUsize::new(0);
        let most = AtomicUsize::new(0);
        let tasks = (0..20).map(|index| {
            let (running, most) = (&running, &most);
            async move {
                let now = running.fetch_add(1, Ordering::SeqCst) + 1;
                most.fetch_max(now, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(5)).await;
                running.fetch_sub(1, Ordering::SeqCst);
                index
            }
        });
        let out = bounded(tasks, 4).await;
        assert_eq!(out, (0..20).collect::<Vec<_>>());
        assert!(most.load(Ordering::SeqCst) <= 4);
    }

    struct FixedMachines(ProviderResult<Vec<Machine>>);

    #[async_trait]
    impl MachineProvider for FixedMachines {
        async fn machines(&self) -> ProviderResult<Vec<Machine>> {
            self.0.clone()
        }
        async fn filesystems(&self) -> ProviderResult<Vec<Filesystem>> {
            Ok(Vec::new())
        }
    }

    struct FixedChecks(Vec<Check>);

    #[async_trait]
    impl CheckProvider for FixedChecks {
        async fn checks(&self) -> ProviderResult<Vec<Check>> {
            Ok(self.0.clone())
        }
    }

    /// A hub whose model list answers and whose queue answers `queue`, or
    /// a model server without a queue when `queue` is `None`.
    struct Hub {
        queue: Option<ProviderResult<paapeos_core::model::ModelTransfers>>,
    }

    #[async_trait]
    impl paapeos_core::ports::ModelProvider for Hub {
        fn name(&self) -> String {
            "Hub".to_string()
        }

        fn url(&self) -> Option<String> {
            self.queue
                .as_ref()
                .map(|_| "https://hub.example.org".to_string())
        }

        async fn models(&self) -> ProviderResult<Vec<paapeos_core::model::Model>> {
            Ok(vec![paapeos_core::model::Model {
                id: "example/tiny-model".to_string(),
                ..paapeos_core::model::Model::default()
            }])
        }

        async fn transfers(&self) -> ProviderResult<paapeos_core::model::ModelTransfers> {
            match &self.queue {
                Some(queue) => queue.clone(),
                None => Err(ProviderError::Unsupported("no queue".to_string())),
            }
        }
    }

    #[tokio::test]
    async fn a_failing_queue_never_hides_the_models() {
        let hubs = |queue| Providers {
            models: vec![Sourced::new("hub", Arc::new(Hub { queue }))],
            ..Providers::default()
        };
        let failed = Err(ProviderError::NotFound(
            "Hangar: HTTP 404: this Hangar has no job list".to_string(),
        ));
        let ml = service(hubs(Some(failed))).machine_learning().await;
        let source = &ml.sources[0];
        assert_eq!(source.models.ready().map(Vec::len), Some(1));
        assert_eq!(
            source.transfers.failure().map(|failure| failure.kind),
            Some(FailureKind::NotFound)
        );
        assert_eq!(source.url.as_deref(), Some("https://hub.example.org"));
        let empty = paapeos_core::model::ModelTransfers {
            items: Vec::new(),
            running: 0,
            queued: 0,
            deferred: 0,
            failed: 0,
            done: 0,
            total: 0,
            complete: true,
        };
        let ml = service(hubs(Some(Ok(empty.clone()))))
            .machine_learning()
            .await;
        assert_eq!(ml.sources[0].transfers, Section::Ready(empty));
        // A model server without a queue: not configured, models as before.
        let ml = service(hubs(None)).machine_learning().await;
        assert_eq!(ml.sources[0].transfers, Section::NotConfigured);
        assert_eq!(ml.sources[0].url, None);
        assert!(ml.sources[0].models.ready().is_some());
    }

    struct Slow;

    #[async_trait]
    impl VaultProvider for Slow {
        async fn status(&self) -> ProviderResult<VaultStatus> {
            tokio::time::sleep(Duration::from_secs(60)).await;
            unreachable!("the time limit fires first")
        }
    }

    struct DownProber;

    #[async_trait]
    impl AppProber for DownProber {
        async fn probe(&self, _url: &str) -> Health {
            Health::Down
        }
    }

    struct UpProber;

    #[async_trait]
    impl AppProber for UpProber {
        async fn probe(&self, _url: &str) -> Health {
            Health::Up
        }
    }

    fn machine(name: &str, up: bool) -> Machine {
        Machine {
            name: name.to_string(),
            instance: format!("{name}:9100"),
            up,
            cpu_percent: None,
            memory_percent: None,
            memory_total_bytes: None,
            root_avail_bytes: None,
            root_size_bytes: None,
        }
    }

    fn check(name: &str, healthy: bool) -> Check {
        Check {
            group: "g".to_string(),
            name: name.to_string(),
            healthy,
            response_ms: None,
            checked_at: None,
            every_seconds: None,
        }
    }

    fn service(providers: Providers) -> Service {
        Service::new(providers, Vec::new(), Duration::from_millis(50))
    }

    #[tokio::test]
    async fn nothing_configured_is_reported_as_such_and_is_healthy() {
        let overview = service(Providers::default()).overview().await;
        assert_eq!(overview.health, Health::Up);
        assert!(overview.attention.is_empty());
        assert_eq!(overview.machines, Section::NotConfigured);
        assert_eq!(overview.checks, Section::NotConfigured);
        assert_eq!(overview.apps, Section::NotConfigured);
    }

    #[tokio::test]
    async fn a_machine_down_and_a_failing_check_need_attention() {
        let providers = Providers {
            machines: vec![Sourced::new(
                "metrics",
                Arc::new(FixedMachines(Ok(vec![
                    machine("a", true),
                    machine("b", false),
                ]))),
            )],
            checks: vec![Sourced::new(
                "checks",
                Arc::new(FixedChecks(vec![check("ok", true), check("bad", false)])),
            )],
            ..Providers::default()
        };
        let overview = service(providers).overview().await;
        assert_eq!(overview.health, Health::Down);
        let titles: Vec<&str> = overview
            .attention
            .iter()
            .map(|a| a.title.as_str())
            .collect();
        assert_eq!(titles, vec!["b", "bad"]);
        assert_eq!(
            overview.checks,
            Section::Ready(CheckSummary {
                healthy: 1,
                total: 2
            })
        );
    }

    #[tokio::test]
    async fn a_provider_error_is_shown_instead_of_data() {
        let providers = Providers {
            machines: vec![Sourced::new(
                "metrics",
                Arc::new(FixedMachines(Err(ProviderError::Unreachable(
                    "prometheus: connection failed".to_string(),
                )))),
            )],
            ..Providers::default()
        };
        let overview = service(providers).overview().await;
        assert_eq!(overview.health, Health::Degraded);
        assert_eq!(
            overview.machines.error(),
            Some("prometheus: connection failed")
        );
        assert_eq!(overview.attention[0].kind, AttentionKind::Provider);
    }

    #[tokio::test]
    async fn a_slow_provider_times_out() {
        let providers = Providers {
            vault: Some(Sourced::new("vault", Arc::new(Slow))),
            ..Providers::default()
        };
        let vault = service(providers).vault().await;
        assert_eq!(vault.status.error(), Some("timed out"));
    }

    #[tokio::test]
    async fn declared_apps_are_probed() {
        let providers = Providers {
            prober: Some(Arc::new(DownProber)),
            ..Providers::default()
        };
        let declared = vec![AppEntry {
            place: None,
            name: "Wiki".to_string(),
            url: "http://wiki.example.test".to_string(),
            category: "docs".to_string(),
        }];
        let service = Service::new(providers, declared, Duration::from_millis(50));
        let apps = service.apps().await;
        let apps = apps.ready().expect("declared apps are listed");
        assert_eq!(apps[0].health, Health::Down);
        assert_eq!(apps[0].source, AppSource::Declared);
    }

    #[tokio::test]
    async fn apps_are_not_probed_again_within_the_cache_time() {
        struct CountingProber(std::sync::atomic::AtomicUsize);

        #[async_trait]
        impl AppProber for CountingProber {
            async fn probe(&self, _url: &str) -> Health {
                self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Health::Up
            }
        }

        let prober = Arc::new(CountingProber(std::sync::atomic::AtomicUsize::new(0)));
        let providers = Providers {
            prober: Some(prober.clone()),
            ..Providers::default()
        };
        let declared = vec![AppEntry {
            place: None,
            name: "Wiki".to_string(),
            url: "http://wiki.example.test".to_string(),
            category: "docs".to_string(),
        }];
        let service = Service::new(providers, declared, Duration::from_millis(50));
        service.apps().await;
        service.overview().await;
        service.apps().await;
        assert_eq!(prober.0.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    struct FixedCluster(Vec<Workload>);

    #[async_trait]
    impl ClusterProvider for FixedCluster {
        async fn nodes(&self) -> ProviderResult<Vec<ClusterNode>> {
            Ok(Vec::new())
        }
        async fn workloads(&self) -> ProviderResult<Vec<Workload>> {
            Ok(self.0.clone())
        }
        async fn exposed_apps(&self) -> ProviderResult<Vec<App>> {
            Ok(Vec::new())
        }
    }

    /// Counts restarts and answers with a fixed result.
    struct FakeControl {
        result: ProviderResult<()>,
        calls: std::sync::Mutex<Vec<String>>,
    }

    impl FakeControl {
        fn answering(result: ProviderResult<()>) -> Arc<FakeControl> {
            Arc::new(FakeControl {
                result,
                calls: std::sync::Mutex::new(Vec::new()),
            })
        }
        fn calls(&self) -> Vec<String> {
            self.calls.lock().unwrap().clone()
        }
    }

    #[async_trait]
    impl WorkloadControl for FakeControl {
        async fn restart(&self, kind: WorkloadKind, workload: &WorkloadRef) -> ProviderResult<()> {
            self.calls
                .lock()
                .unwrap()
                .push(format!("{kind} {workload}"));
            self.result.clone()
        }
    }

    /// An audit log that cannot be written.
    struct BrokenAudit;

    #[async_trait]
    impl AuditLog for BrokenAudit {
        async fn record(&self, _event: AuditEvent) -> ProviderResult<()> {
            Err(ProviderError::Unreachable("disk full".to_string()))
        }
        async fn recent(&self, _limit: usize) -> ProviderResult<Vec<AuditEvent>> {
            Ok(Vec::new())
        }
    }

    fn principal(name: &str, role: Role) -> Principal {
        Principal {
            name: name.to_string(),
            role,
        }
    }

    fn acting_service(
        control: &Arc<FakeControl>,
        audit: Arc<dyn AuditLog>,
        workloads: Vec<Workload>,
    ) -> Service {
        let providers = Providers {
            cluster: vec![Sourced::new("cluster", Arc::new(FixedCluster(workloads)))],
            control: vec![Sourced::new("cluster", control.clone())],
            ..Providers::default()
        };
        Service::new(providers, Vec::new(), Duration::from_millis(200))
            .with_actions(Actions {
                restart_namespaces: vec!["web".to_string()],
                ..Actions::default()
            })
            .with_audit(audit)
    }

    fn site() -> WorkloadRef {
        "cluster/web/site".parse().unwrap()
    }

    #[test]
    fn the_throttle_counts_per_caller_and_per_window() {
        let throttle = Throttle::default();
        let limit = ActionLimit {
            burst: 2,
            window: Duration::from_secs(60),
        };
        let start = Instant::now();
        assert_eq!(throttle.admit("tv", limit, start), Admission::Allowed);
        assert_eq!(throttle.admit("tv", limit, start), Admission::Allowed);
        let later = start + Duration::from_secs(20);
        assert_eq!(
            throttle.admit("tv", limit, later),
            Admission::FirstOver(Duration::from_secs(40))
        );
        assert!(matches!(
            throttle.admit("tv", limit, later),
            Admission::Over(_)
        ));
        // Another caller has a window of its own.
        assert_eq!(throttle.admit("phone", limit, later), Admission::Allowed);
        // A new window starts once the old one is over.
        let next = start + Duration::from_secs(61);
        assert_eq!(throttle.admit("tv", limit, next), Admission::Allowed);
    }

    #[tokio::test]
    async fn a_flood_of_attempts_records_only_up_to_the_limit() {
        let control = FakeControl::answering(Ok(()));
        let store = Arc::new(MemoryStore::default());
        let service =
            acting_service(&control, store.clone(), Vec::new()).with_action_limit(ActionLimit {
                burst: 3,
                window: Duration::from_secs(60),
            });
        let viewer = principal("tv", Role::Viewer);
        for _ in 0..3 {
            let event = service
                .restart(&viewer, WorkloadKind::Service, site())
                .await
                .unwrap();
            assert_eq!(event.outcome.slug(), "refused");
        }
        for _ in 0..50 {
            let error = service
                .restart(&viewer, WorkloadKind::Service, site())
                .await
                .unwrap_err();
            assert!(matches!(error, ActionError::TooMany { .. }), "{error}");
        }
        let log = store.recent(100).await.unwrap();
        assert_eq!(log.len(), 4, "three refusals and one note of the flood");
        assert!(
            matches!(&log[0].outcome, AuditOutcome::Refused(why) if why.contains("more than 3"))
        );
        // An operator is not held back by a viewer's flood.
        let event = service
            .restart(
                &principal("phone", Role::Operator),
                WorkloadKind::Service,
                site(),
            )
            .await
            .unwrap();
        assert_eq!(event.outcome, AuditOutcome::Succeeded);
    }

    #[tokio::test]
    async fn an_operator_restarts_and_both_steps_are_audited() {
        let control = FakeControl::answering(Ok(()));
        let store = Arc::new(MemoryStore::default());
        let service = acting_service(&control, store.clone(), Vec::new());
        let event = service
            .restart(
                &principal("phone", Role::Operator),
                WorkloadKind::Service,
                site(),
            )
            .await
            .expect("audited");
        assert_eq!(event.outcome, AuditOutcome::Succeeded);
        assert_eq!(event.actor, "phone");
        assert_eq!(event.action, RESTART_ACTION);
        assert_eq!(event.target, "service cluster/web/site");
        assert_eq!(control.calls(), vec!["service cluster/web/site"]);
        let log = store.recent(10).await.unwrap();
        let outcomes: Vec<&str> = log.iter().map(|event| event.outcome.slug()).collect();
        assert_eq!(outcomes, vec!["succeeded", "requested"]);
    }

    #[tokio::test]
    async fn refusals_are_audited_and_nothing_is_restarted() {
        let control = FakeControl::answering(Ok(()));
        let store = Arc::new(MemoryStore::default());
        let service = acting_service(&control, store.clone(), Vec::new());
        let viewer = service
            .restart(
                &principal("tv", Role::Viewer),
                WorkloadKind::Service,
                site(),
            )
            .await
            .unwrap();
        assert!(
            matches!(viewer.outcome, AuditOutcome::Refused(ref why) if why.contains("operator"))
        );
        let elsewhere = service
            .restart(
                &principal("phone", Role::Operator),
                WorkloadKind::Replicated,
                "cluster/kube-system/coredns".parse().unwrap(),
            )
            .await
            .unwrap();
        assert!(
            matches!(elsewhere.outcome, AuditOutcome::Refused(ref why) if why.contains("restart_namespaces"))
        );
        let invalid = service
            .restart(
                &principal("phone", Role::Operator),
                WorkloadKind::Service,
                WorkloadRef::new("cluster", "web".to_string(), "Site?x=1".to_string()),
            )
            .await
            .unwrap();
        assert_eq!(invalid.outcome.slug(), "refused");
        let unknown = service
            .restart(
                &principal("phone", Role::Operator),
                WorkloadKind::Unknown,
                site(),
            )
            .await
            .unwrap();
        assert!(
            matches!(unknown.outcome, AuditOutcome::Refused(ref why) if why.contains("not a kind of workload"))
        );
        assert!(control.calls().is_empty());
        assert_eq!(store.recent(10).await.unwrap().len(), 4);
    }

    #[tokio::test]
    async fn a_failed_restart_is_audited_as_failed() {
        let control = FakeControl::answering(Err(ProviderError::Unauthorized(
            "kubernetes: HTTP 403".into(),
        )));
        let store = Arc::new(MemoryStore::default());
        let service = acting_service(&control, store.clone(), Vec::new());
        let event = service
            .restart(
                &principal("phone", Role::Operator),
                WorkloadKind::Service,
                site(),
            )
            .await
            .unwrap();
        assert_eq!(
            event.outcome,
            AuditOutcome::Failed("kubernetes: HTTP 403".to_string())
        );
        // The log gives the event its id as it writes it.
        let written = store.recent(10).await.unwrap().remove(0);
        assert!(!written.id.is_empty());
        assert_eq!(
            AuditEvent {
                id: String::new(),
                ..written
            },
            event
        );
    }

    #[tokio::test]
    async fn without_a_working_audit_log_nothing_is_done() {
        let control = FakeControl::answering(Ok(()));
        let broken = acting_service(&control, Arc::new(BrokenAudit), Vec::new());
        let operator = principal("phone", Role::Operator);
        assert!(broken
            .restart(&operator, WorkloadKind::Service, site())
            .await
            .is_err());
        let providers = Providers {
            control: vec![Sourced::new("cluster", control.clone())],
            ..Providers::default()
        };
        let unaudited = Service::new(providers, Vec::new(), Duration::from_millis(200))
            .with_actions(Actions {
                restart_namespaces: vec!["web".to_string()],
                ..Actions::default()
            });
        assert!(unaudited
            .restart(&operator, WorkloadKind::Service, site())
            .await
            .is_err());
        assert!(control.calls().is_empty());
        assert!(!unaudited.may_restart(Some(&operator), "cluster", "web"));
    }

    #[tokio::test]
    async fn the_infra_screen_offers_restarts_only_to_operators() {
        let control = FakeControl::answering(Ok(()));
        let workload = |namespace: &str| Workload {
            source: "cluster".to_string(),
            scope: namespace.to_string(),
            name: "site".to_string(),
            kind: WorkloadKind::Service,
            ready: 1,
            desired: 1,
            verbs: vec![
                WorkloadVerb::Restart,
                WorkloadVerb::Diagnose,
                WorkloadVerb::Logs,
            ],
            rollout: None,
        };
        let service = acting_service(
            &control,
            Arc::new(MemoryStore::default()),
            vec![workload("web"), workload("other")],
        );
        async fn commands(service: &Service, caller: Option<&Principal>) -> usize {
            let i18n = paapeos_core::presentation::i18n::I18n::load().unwrap();
            let tx = screens::Texts {
                i18n: &i18n,
                lang: paapeos_core::presentation::i18n::Lang::En,
                site: "Lab",
                adapters: &[],
                caller,
                asker: &paapeos_core::people::NOBODY,
            };
            let screen = service.screen(Module::Infra, &tx).await;
            let json = serde_json::to_value(&screen).unwrap();
            json.to_string().matches("\"restart_workload\"").count()
        }
        assert_eq!(commands(&service, None).await, 0);
        assert_eq!(
            commands(&service, Some(&principal("tv", Role::Viewer))).await,
            0
        );
        assert_eq!(
            commands(&service, Some(&principal("phone", Role::Operator))).await,
            1,
            "only the workload in an allowed namespace"
        );
    }

    #[tokio::test]
    async fn health_is_sampled_kept_and_pruned() {
        let store = Arc::new(MemoryStore::default());
        let services = vec![ServiceInfo {
            place: None,
            id: "wiki".to_string(),
            name: "Wiki".to_string(),
            adapter: "web".to_string(),
            capabilities: Vec::new(),
            modules: Vec::new(),
            health_url: None,
            url_is_page: true,
            url: None,
            runs_on: None,
        }];
        let service = Service::new(Providers::default(), Vec::new(), Duration::from_millis(200))
            .with_services(services)
            .with_history(store.clone(), Some(Duration::from_secs(100)));
        assert_eq!(service.sample_health(1_000).await.unwrap(), 1);
        assert_eq!(service.sample_health(1_060).await.unwrap(), 1);
        assert_eq!(service.sample_health(1_150).await.unwrap(), 1);
        let Some(Section::Ready(samples)) = service.history("wiki", 10).await else {
            panic!("the wiki has a history");
        };
        assert_eq!(samples.len(), 2, "the sample at 1000 is older than 100 s");
        assert_eq!(samples[0].health, Health::Unknown);
        assert!(service.history("nothing", 10).await.is_none());
        let without = Service::new(Providers::default(), Vec::new(), Duration::from_millis(200));
        assert_eq!(without.sample_health(1).await.unwrap(), 0);
    }

    async fn with_bus(service: Service, store: &Arc<MemoryStore>) -> Service {
        let bus = Arc::new(
            events::Bus::new(
                store.clone(),
                Arc::new(paapeos_core::ports::SystemClock),
                100,
                4,
            )
            .await
            .unwrap(),
        );
        service.with_notifier(Arc::new(events::Notifier::new(bus, store.clone(), None)))
    }

    async fn published(store: &MemoryStore) -> Vec<EventKind> {
        use paapeos_core::ports::EventLog;
        store
            .read(0, 100)
            .await
            .unwrap()
            .events
            .into_iter()
            .map(|event| event.kind)
            .collect()
    }

    #[tokio::test]
    async fn a_confirmed_change_of_health_is_published_and_the_start_is_not() {
        let store = Arc::new(MemoryStore::default());
        let service = with_bus(
            Service::new(Providers::default(), Vec::new(), Duration::from_millis(200)),
            &store,
        )
        .await;
        let start = Instant::now();
        let sample = |minute: u64, health| {
            let (service, samples) = (&service, [("wiki".to_string(), health)]);
            async move {
                let at = start + Duration::from_secs(60 * minute);
                service.publish_changes(at, &samples).await;
            }
        };
        for (minute, health) in [Health::Up, Health::Up, Health::Down, Health::Up]
            .into_iter()
            .enumerate()
        {
            sample(minute as u64, health).await;
        }
        assert!(published(&store).await.is_empty(), "one failed probe");
        sample(4, Health::Down).await;
        sample(5, Health::Down).await;
        assert_eq!(
            published(&store).await,
            [EventKind::HealthChanged {
                subject: "wiki".into(),
                from: Health::Up,
                to: Health::Down
            }]
        );
    }

    /// Machines and their disks, which answer as the test says now.
    #[derive(Default)]
    struct Disks(
        std::sync::Mutex<Option<Vec<Disk>>>,
        std::sync::Mutex<Vec<Machine>>,
    );

    #[async_trait]
    impl MachineProvider for Disks {
        async fn machines(&self) -> ProviderResult<Vec<Machine>> {
            Ok(self.1.lock().unwrap().clone())
        }
        async fn filesystems(&self) -> ProviderResult<Vec<Filesystem>> {
            Ok(Vec::new())
        }
        async fn disks(&self) -> ProviderResult<Vec<Disk>> {
            let disks = self.0.lock().unwrap().clone();
            disks.ok_or_else(|| ProviderError::Unreachable("away".into()))
        }
    }

    fn failing_disk() -> Disk {
        Disk {
            machine: "nas".to_string(),
            device: "sdb".to_string(),
            model: Some("Disk 8TB".to_string()),
            capacity_bytes: None,
            smart_passed: Some(false),
            temperature_celsius: None,
            reallocated_sectors: None,
            pending_sectors: None,
            power_on_hours: None,
            ..Disk::default()
        }
    }

    /// One sample that asks every source again.
    async fn sample_now(service: &Service) {
        service.caches.overview.clear();
        service.services_cache.clear();
        service.apps_cache.clear();
        service.agents_cache.clear();
        // Two readings are never of the same instant.
        tokio::time::sleep(Duration::from_millis(20)).await;
        service.sample_health(1).await.unwrap();
    }

    fn info(id: &str, health_url: Option<&str>) -> ServiceInfo {
        ServiceInfo {
            place: None,
            id: id.into(),
            name: id.into(),
            adapter: "prometheus".into(),
            capabilities: Vec::new(),
            modules: vec![Module::Infra],
            url: health_url.map(str::to_string),
            runs_on: None,
            health_url: health_url.map(str::to_string),
            url_is_page: true,
        }
    }

    /// A server with one machine up and one down, a pool, a disk, and a
    /// check that passes and one that fails.
    struct Measured;

    #[async_trait]
    impl MachineProvider for Measured {
        async fn machines(&self) -> ProviderResult<Vec<Machine>> {
            let machine = |name: &str, up| Machine {
                name: name.to_string(),
                instance: format!("{name}.example.org:9100"),
                up,
                cpu_percent: Some(57.0),
                memory_percent: Some(94.0),
                memory_total_bytes: None,
                root_avail_bytes: Some(250),
                root_size_bytes: Some(1_000),
            };
            Ok(vec![machine("alfa", true), machine("beta", false)])
        }
        async fn filesystems(&self) -> ProviderResult<Vec<Filesystem>> {
            Ok(Vec::new())
        }
        async fn pools(&self) -> ProviderResult<Vec<Pool>> {
            Ok(vec![Pool {
                machine: "alfa".to_string(),
                name: "tank".to_string(),
                state: "online".to_string(),
                size_bytes: Some(200),
                free_bytes: Some(50),
            }])
        }
        async fn disks(&self) -> ProviderResult<Vec<Disk>> {
            Ok(vec![Disk {
                temperature_celsius: Some(41.0),
                machine: "alfa".to_string(),
                ..failing_disk()
            }])
        }
    }

    #[tokio::test]
    async fn a_round_keeps_the_numbers_it_read_for_who_sees_their_source() {
        use crate::screens::history::Thing;
        use paapeos_core::ports::Measure;
        const NOW: u64 = 20_000 * 86_400;
        let store = Arc::new(MemoryStore::default());
        let check = |name: &str, healthy| Check {
            group: "web".to_string(),
            name: name.to_string(),
            healthy,
            response_ms: Some(14),
            checked_at: None,
            every_seconds: None,
        };
        let build = |retention| {
            let providers = Providers {
                machines: vec![Sourced::new("metrics", Arc::new(Measured))],
                checks: vec![Sourced::new(
                    "status",
                    Arc::new(FixedChecks(vec![check("wiki", true), check("mail", false)])),
                )],
                ..Providers::default()
            };
            Service::new(providers, Vec::new(), Duration::from_millis(200))
                .with_history(store.clone(), retention)
                .with_measures(store.clone())
        };
        let service = with_bus(build(Some(Duration::from_secs(86_400))), &store).await;
        let alfa = Thing::Machine("alfa");
        assert_eq!(
            service.measures_at(NOW).day(alfa, Measure::Memory).await,
            None,
            "a new server has nothing"
        );
        service.sample_health(NOW).await.unwrap();

        let kept = service.measures_at(NOW);
        let tank = Thing::Pool {
            machine: "alfa",
            name: "tank",
        };
        let disk = Thing::Disk {
            machine: "alfa",
            device: "sdb",
        };
        let wiki = Thing::Check {
            group: "web",
            name: "wiki",
        };
        for (thing, measure, value) in [
            (alfa, Measure::Processor, 57.0),
            (alfa, Measure::Memory, 94.0),
            (alfa, Measure::Disk, 75.0),
            (tank, Measure::Used, 75.0),
            (disk, Measure::Temperature, 41.0),
            (wiki, Measure::Response, 14.0),
        ] {
            let day = kept.day(thing, measure).await.expect("a day");
            assert_eq!((day.len(), day[95]), (96, Some(value)), "{thing:?}");
            assert_eq!(day[..95], vec![None; 95]);
            let month = kept.month(thing, measure).await.expect("a month");
            assert_eq!((month.len(), month[31]), (32, Some(value)), "{thing:?}");
            assert_eq!(kept.before(thing, measure).await, None);
        }
        // A day on, what was read is the day before.
        let tomorrow = service.measures_at(NOW + 95 * 900);
        assert_eq!(tomorrow.before(alfa, Measure::Memory).await, Some(94.0));
        // A machine that is down said nothing, and a failed check had no
        // answer to time.
        let beta = Thing::Machine("beta");
        assert_eq!(kept.day(beta, Measure::Memory).await, None);
        let mail = Thing::Check {
            group: "web",
            name: "mail",
        };
        assert_eq!(kept.day(mail, Measure::Response).await, None);
        // Who sees no source of it, and a server that keeps no history.
        let nobody = Service::new(Providers::default(), Vec::new(), Duration::from_secs(1))
            .with_history(store.clone(), Some(Duration::from_secs(1)))
            .with_measures(store.clone());
        assert_eq!(
            nobody.measures_at(NOW).day(alfa, Measure::Memory).await,
            None
        );
        let off = build(None);
        assert_eq!(
            off.measures_at(NOW).month(alfa, Measure::Memory).await,
            None
        );
    }

    #[tokio::test]
    async fn a_failing_disk_is_told_once_through_a_restart_and_an_absent_source() {
        let store = Arc::new(MemoryStore::default());
        let source = Arc::new(Disks::default());
        let build = || async {
            let providers = Providers {
                machines: vec![Sourced::new("metrics", source.clone())],
                ..Providers::default()
            };
            let service = Service::new(providers, Vec::new(), Duration::from_millis(200))
                .with_services(vec![info("metrics", None)])
                .with_state(store.clone())
                .with_confirmation(2, true);
            with_bus(service, &store).await
        };
        let answers = |disks: Option<Vec<Disk>>| *source.0.lock().unwrap() = disks;
        let told = || async {
            let mut out = Vec::new();
            for kind in published(&store).await {
                match kind {
                    EventKind::AttentionChanged {
                        what,
                        title,
                        source,
                        over,
                        ..
                    } => out.push((what, title, source, over)),
                    other => panic!("{other:?}"),
                }
            }
            out
        };
        let of_disk = |over| {
            let title = "nas · sdb".to_string();
            (AttentionKind::Storage, title, Some("metrics".into()), over)
        };

        let mut service = build().await;
        answers(Some(vec![failing_disk()]));
        sample_now(&service).await;
        assert!(told().await.is_empty(), "seen once");
        sample_now(&service).await;
        assert_eq!(told().await, [of_disk(false)]);
        // Away for three samples, a restart, and still failing.
        answers(None);
        for _ in 0..3 {
            sample_now(&service).await;
        }
        service = build().await;
        sample_now(&service).await;
        sample_now(&service).await;
        answers(Some(vec![failing_disk()]));
        sample_now(&service).await;
        sample_now(&service).await;
        assert_eq!(told().await, [of_disk(false)], "one message in all");
        answers(Some(Vec::new()));
        sample_now(&service).await;
        assert_eq!(told().await.len(), 1, "one answer is no all-clear");
        sample_now(&service).await;
        assert_eq!(told().await, [of_disk(false), of_disk(true)]);
    }

    #[tokio::test]
    async fn a_failing_disk_is_not_over_because_its_machine_went_away() {
        let over = |told: &[EventKind]| -> Vec<bool> {
            let storage = |kind: &EventKind| match kind {
                EventKind::AttentionChanged {
                    what: AttentionKind::Storage,
                    over,
                    ..
                } => Some(*over),
                _ => None,
            };
            told.iter().filter_map(storage).collect()
        };
        let well = Disk {
            smart_passed: Some(true),
            ..failing_disk()
        };
        // `listed` says whether the source lists the machine by the name the
        // disk gives it; `down` is how the list is while it is away.
        for (listed, down) in [
            (true, vec![machine("nas", false)]),
            (true, vec![machine("other", true)]),
            (false, vec![machine("other", true)]),
        ] {
            let store = Arc::new(MemoryStore::default());
            let source = Arc::new(Disks::default());
            let build = || async {
                let providers = Providers {
                    machines: vec![Sourced::new("metrics", source.clone())],
                    ..Providers::default()
                };
                let service = Service::new(providers, Vec::new(), Duration::from_millis(200))
                    .with_services(vec![info("metrics", None)])
                    .with_state(store.clone())
                    .with_confirmation(2, true);
                with_bus(service, &store).await
            };
            let answers = |disks: Vec<Disk>, machines: &[Machine]| {
                *source.0.lock().unwrap() = Some(disks);
                *source.1.lock().unwrap() = machines.to_vec();
            };
            let there = [machine(if listed { "nas" } else { "other" }, true)];
            let mut service = build().await;
            answers(vec![failing_disk()], &there);
            for _ in 0..2 {
                sample_now(&service).await;
            }
            assert_eq!(over(&published(&store).await), [false]);

            answers(Vec::new(), &down);
            for _ in 0..3 {
                sample_now(&service).await;
            }
            // Remembered through a restart.
            service = build().await;
            for _ in 0..3 {
                sample_now(&service).await;
            }
            let told = over(&published(&store).await);
            if !listed {
                assert_eq!(told, [false, true], "no machine to wait for");
                continue;
            }
            assert_eq!(told, [false], "{down:?}");

            answers(vec![failing_disk()], &there);
            for _ in 0..3 {
                sample_now(&service).await;
            }
            assert_eq!(over(&published(&store).await), [false], "still failing");
            answers(vec![well.clone()], &there);
            for _ in 0..4 {
                sample_now(&service).await;
            }
            assert_eq!(over(&published(&store).await), [false, true]);
        }
    }

    #[tokio::test]
    async fn a_source_that_refuses_while_its_service_is_up_is_told_once() {
        let store = Arc::new(MemoryStore::default());
        let refused = ProviderError::Unauthorized("wrong token".into());
        let failing = Arc::new(FixedMachines(Err(refused)));
        let providers = Providers {
            machines: vec![Sourced::new("metrics", failing as Arc<_>)],
            prober: Some(Arc::new(UpProber)),
            ..Providers::default()
        };
        let service = Service::new(providers, Vec::new(), Duration::from_millis(200))
            .with_services(vec![info("metrics", Some("http://192.0.2.9:9090"))])
            .with_state(store.clone())
            .with_confirmation(2, true);
        let service = with_bus(service, &store).await;
        for _ in 0..4 {
            sample_now(&service).await;
        }
        let told = published(&store).await;
        let [EventKind::AttentionChanged {
            what: AttentionKind::Provider,
            source: Some(source),
            over: false,
            ..
        }] = told.as_slice()
        else {
            panic!("{told:?}");
        };
        assert_eq!(source, "metrics");
    }

    #[test]
    fn a_check_speaks_of_the_service_it_names_and_of_no_other_with_its_adapter() {
        let of = |id: &str, adapter: &str| ServiceInfo {
            adapter: adapter.into(),
            ..info(id, None)
        };
        let check = |name: &str| Check {
            group: "apps".into(),
            name: name.into(),
            healthy: true,
            response_ms: None,
            checked_at: None,
            every_seconds: None,
        };
        let all = [
            of("wiki", "web"),
            of("films", "library"),
            of("songs", "library"),
            of("names", "resolver"),
        ];
        let named = |name: &str| -> Vec<&str> {
            let named = all
                .iter()
                .filter(|one| check_rank(&all, one, &check(name)).is_some());
            named.map(|one| one.id.as_str()).collect()
        };
        assert_eq!(named("Wiki"), ["wiki"]);
        // A check called as the adapter of many, or as that of any page, is
        // of none of them; as that of one alone, it is of that one.
        assert_eq!(named("web"), [""; 0]);
        assert_eq!(named("library"), [""; 0]);
        assert_eq!(named("resolver"), ["names"]);
    }

    #[tokio::test]
    async fn the_outage_of_a_sampled_service_is_told_as_its_health_alone() {
        let failing = || {
            let error = ProviderError::Unreachable("connection failed".into());
            Sourced::new("metrics", Arc::new(FixedMachines(Err(error))) as Arc<_>)
        };
        let url = "http://192.0.2.9:9090";
        let app = AppEntry {
            place: None,
            name: "metrics".into(),
            url: url.into(),
            category: "lab".into(),
        };
        let told = |service: ServiceInfo, app: AppEntry| async move {
            let store = Arc::new(MemoryStore::default());
            let providers = Providers {
                machines: vec![failing()],
                prober: Some(Arc::new(DownProber)),
                ..Providers::default()
            };
            let service = Service::new(providers, vec![app], Duration::from_millis(200))
                .with_services(vec![service])
                .with_state(store.clone())
                .with_confirmation(2, true);
            let service = with_bus(service, &store).await;
            for _ in 0..3 {
                sample_now(&service).await;
            }
            let shown = service.overview().await.attention;
            let (of_it, others): (Vec<_>, Vec<_>) =
                shown.into_iter().partition(|one| one.title == "metrics");
            let [card] = &of_it[..] else {
                panic!("one card for the service: {of_it:?} {others:?}");
            };
            assert!(card.symptoms.contains(&"machines".to_string()), "{card:?}");
            let others: Vec<String> = others.into_iter().map(|one| one.title).collect();
            (others, published(&store).await)
        };
        let (others, events) = told(info("metrics", Some(url)), app.clone()).await;
        assert_eq!(others, [""; 0]);
        assert_eq!(
            events,
            [EventKind::HealthChanged {
                subject: "metrics".into(),
                from: Health::Unknown,
                to: Health::Down
            }]
        );
        // A service nobody can ask how it is, and an app that is no service.
        let other = AppEntry {
            place: None,
            name: "Wiki".into(),
            url: "https://wiki.example.org".into(),
            category: "docs".into(),
        };
        let (others, events) = told(info("metrics", None), other).await;
        assert_eq!(others, ["Wiki"]);
        let mut whats: Vec<(AttentionKind, Option<String>)> = events
            .into_iter()
            .map(|kind| match kind {
                EventKind::AttentionChanged { what, source, .. } => (what, source),
                other => panic!("{other:?}"),
            })
            .collect();
        whats.sort_by_key(|(what, _)| what.text_key());
        assert_eq!(
            whats,
            [
                (AttentionKind::App, None),
                (AttentionKind::Provider, Some("metrics".into()))
            ]
        );
    }

    #[tokio::test]
    async fn every_audited_restart_is_published() {
        let control = FakeControl::answering(Ok(()));
        let store = Arc::new(MemoryStore::default());
        let service = with_bus(acting_service(&control, store.clone(), Vec::new()), &store).await;
        service
            .restart(
                &principal("phone", Role::Operator),
                WorkloadKind::Service,
                site(),
            )
            .await
            .unwrap();
        service
            .restart(
                &principal("tv", Role::Viewer),
                WorkloadKind::Service,
                site(),
            )
            .await
            .unwrap();
        let outcomes: Vec<String> = published(&store)
            .await
            .iter()
            .map(|kind| match kind {
                EventKind::ActionRan {
                    action, outcome, ..
                } => {
                    format!("{action} {}", outcome.slug())
                }
                other => other.slug().to_string(),
            })
            .collect();
        assert_eq!(
            outcomes,
            ["workload.restart succeeded", "workload.restart refused"]
        );
    }

    fn agent_entry(name: &str, workload: &str) -> AgentEntry {
        AgentEntry {
            name: name.to_string(),
            role: String::new(),
            url: None,
            workload: Some(workload.to_string()),
        }
    }

    #[tokio::test]
    async fn an_agent_follows_its_workload_and_a_missing_one_is_down() {
        let providers = Providers {
            cluster: vec![Sourced::new(
                "cluster",
                Arc::new(FixedCluster(vec![Workload {
                    source: "cluster".to_string(),
                    scope: "ai".to_string(),
                    name: "assistant".to_string(),
                    kind: WorkloadKind::Replicated,
                    ready: 1,
                    desired: 1,
                    verbs: vec![
                        WorkloadVerb::Restart,
                        WorkloadVerb::Diagnose,
                        WorkloadVerb::Logs,
                    ],
                    rollout: None,
                }])),
            )],
            ..Providers::default()
        };
        let service = service(providers).with_agents(vec![
            agent_entry("Assistant", "ai/assistant"),
            agent_entry("Gone", "ai/gone"),
        ]);
        let agents = service.agents().await;
        let agents = agents.ready().expect("declared agents are listed");
        assert_eq!(agents[0].health, Health::Up);
        assert_eq!(agents[0].workload.as_ref().map(|w| w.ready), Some(1));
        assert_eq!(agents[1].health, Health::Down);
        assert!(agents[1].workload.is_none());

        let overview = service.overview().await;
        assert_eq!(overview.health, Health::Down);
        assert_eq!(overview.attention[0].kind, AttentionKind::Agent);
        assert_eq!(overview.attention[0].title, "Gone");
    }

    #[tokio::test]
    async fn an_agent_without_a_cluster_is_unknown_not_down() {
        let service = service(Providers::default())
            .with_agents(vec![agent_entry("Assistant", "ai/assistant")]);
        let agents = service.agents().await;
        assert_eq!(agents.ready().unwrap()[0].health, Health::Unknown);
        assert!(service.overview().await.attention.is_empty());
    }

    struct IngressCluster(Vec<IngressRoute>);

    #[async_trait]
    impl ClusterProvider for IngressCluster {
        async fn nodes(&self) -> ProviderResult<Vec<ClusterNode>> {
            Ok(Vec::new())
        }
        async fn workloads(&self) -> ProviderResult<Vec<Workload>> {
            Ok(Vec::new())
        }
        async fn exposed_apps(&self) -> ProviderResult<Vec<App>> {
            Ok(Vec::new())
        }
        async fn ingresses(&self) -> ProviderResult<Vec<IngressRoute>> {
            Ok(self.0.clone())
        }
    }

    /// Answers from a table of (server, name) to address; anything else is not found.
    struct FixedDns(Vec<(&'static str, &'static str, &'static str)>);

    #[async_trait]
    impl DnsClient for FixedDns {
        async fn lookup(&self, server: &str, name: &str) -> DnsOutcome {
            if server == "192.0.2.99" {
                return DnsOutcome::Failed("timed out".to_string());
            }
            self.0
                .iter()
                .find(|(s, n, _)| *s == server && *n == name)
                .map_or(DnsOutcome::NotFound, |(_, _, address)| {
                    DnsOutcome::Addresses(vec![address.to_string()])
                })
        }
    }

    fn network(names: &[&str], resolvers: &[(&str, &str)]) -> NetworkConfig {
        NetworkConfig {
            resolvers: resolvers
                .iter()
                .map(|(name, address)| paapeos_core::config::ResolverEntry {
                    name: name.to_string(),
                    address: address.to_string(),
                })
                .collect(),
            names: names.iter().map(|name| name.to_string()).collect(),
            ..NetworkConfig::default()
        }
    }

    #[tokio::test]
    async fn a_name_only_one_dns_server_knows_needs_attention() {
        let providers = Providers {
            dns: Some(Arc::new(FixedDns(vec![
                ("192.0.2.1", "git.home.test", "10.0.0.5"),
                ("192.0.2.2", "git.home.test", "10.0.0.5"),
                ("192.0.2.1", "wiki.home.test", "10.0.0.6"),
            ]))),
            ..Providers::default()
        };
        let declared = vec![AppEntry {
            place: None,
            name: "Wiki".to_string(),
            url: "http://Wiki.home.test:8080/start".to_string(),
            category: "docs".to_string(),
        }];
        let service =
            Service::new(providers, declared, Duration::from_millis(50)).with_network(network(
                &["git.home.test"],
                &[("Main", "192.0.2.1"), ("Backup", "192.0.2.2")],
            ));
        let network = service.network().await;
        let dns = network.dns.ready().expect("dns is configured");
        let names: Vec<(&str, Health)> = dns
            .names
            .iter()
            .map(|name| (name.name.as_str(), name.health))
            .collect();
        assert_eq!(
            names,
            vec![
                ("git.home.test", Health::Up),
                ("wiki.home.test", Health::Down)
            ]
        );
        assert!(dns.resolvers.iter().all(|r| r.health == Health::Up));

        let overview = service.overview().await;
        let item = overview
            .attention
            .iter()
            .find(|item| item.kind == AttentionKind::Dns)
            .expect("the missing name is reported");
        assert_eq!(item.title, "wiki.home.test");
        assert_eq!(item.detail, "Backup");
    }

    #[tokio::test]
    async fn every_ingress_host_is_compared_on_all_dns_servers() {
        let providers = Providers {
            dns: Some(Arc::new(FixedDns(vec![
                ("192.0.2.1", "git.example.org", "192.0.2.10"),
                ("192.0.2.2", "git.example.org", "192.0.2.10"),
                ("192.0.2.1", "vault.example.org", "192.0.2.11"),
            ]))),
            cluster: vec![Sourced::new(
                "cluster",
                Arc::new(IngressCluster(vec![IngressRoute {
                    namespace: "web".to_string(),
                    name: "router".to_string(),
                    class: None,
                    hosts: vec![
                        "git.example.org".to_string(),
                        "vault.example.org".to_string(),
                    ],
                    tls: false,
                    addresses: Vec::new(),
                }])),
            )],
            ..Providers::default()
        };
        let service = Service::new(providers, Vec::new(), Duration::from_millis(50)).with_network(
            network(&[], &[("Main", "192.0.2.1"), ("Backup", "192.0.2.2")]),
        );
        let network = service.network().await;
        let dns = network.dns.ready().expect("dns is configured");
        let names: Vec<(&str, Health)> = dns
            .names
            .iter()
            .map(|name| (name.name.as_str(), name.health))
            .collect();
        assert_eq!(
            names,
            vec![
                ("git.example.org", Health::Up),
                ("vault.example.org", Health::Down),
            ]
        );
        let overview = service.overview().await;
        let item = overview
            .attention
            .iter()
            .find(|item| item.kind == AttentionKind::Dns)
            .expect("the missing ingress host is reported");
        assert_eq!(item.title, "vault.example.org");
        assert_eq!(item.detail, "Backup");
    }

    #[tokio::test]
    async fn a_dns_server_that_is_down_is_reported_once() {
        let providers = Providers {
            dns: Some(Arc::new(FixedDns(vec![
                ("192.0.2.1", "a.home.test", "10.0.0.5"),
                ("192.0.2.1", "b.home.test", "10.0.0.6"),
            ]))),
            ..Providers::default()
        };
        let service = service(providers).with_network(network(
            &["a.home.test", "b.home.test"],
            &[("Main", "192.0.2.1"), ("Backup", "192.0.2.99")],
        ));
        let overview = service.overview().await;
        let titles: Vec<&str> = overview
            .attention
            .iter()
            .map(|item| item.title.as_str())
            .collect();
        assert_eq!(titles, vec!["Backup"]);
    }

    #[test]
    fn servers_that_disagree_matter_only_for_private_addresses() {
        let answers = |a: &str, b: &str| {
            vec![
                DnsAnswer {
                    resolver: "Main".to_string(),
                    outcome: DnsOutcome::Addresses(vec![a.to_string()]),
                },
                DnsAnswer {
                    resolver: "Backup".to_string(),
                    outcome: DnsOutcome::Addresses(vec![b.to_string()]),
                },
            ]
        };
        assert_eq!(name_health(&answers("10.0.0.1", "10.0.0.1")), Health::Up);
        assert_eq!(
            name_health(&answers("10.0.0.1", "10.0.0.2")),
            Health::Degraded
        );
        assert_eq!(
            name_health(&answers("203.0.113.1", "203.0.113.2")),
            Health::Up
        );
    }

    #[test]
    fn only_names_are_asked_to_dns_servers() {
        assert_eq!(
            dns_name_of("https://git.home.test:3000/x"),
            Some("git.home.test".to_string())
        );
        assert_eq!(dns_name_of("http://192.0.2.7:8080/"), None);
        assert_eq!(dns_name_of("http://[2001:db8::1]/"), None);
        assert_eq!(dns_name_of("http://localhost:8080/"), None);
    }

    #[test]
    fn addresses_are_compared_by_host() {
        assert!(same_address("http://a.test/", "https://A.test/path"));
        assert!(!same_address("http://a.test", "http://b.test"));
    }

    #[tokio::test]
    async fn every_screen_survives_a_json_round_trip() {
        let mut busy = machine("node-1", true);
        busy.cpu_percent = Some(42.0);
        busy.root_size_bytes = Some(100 * 1024 * 1024 * 1024);
        busy.root_avail_bytes = Some(40 * 1024 * 1024 * 1024);
        let providers = Providers {
            machines: vec![Sourced::new(
                "metrics",
                Arc::new(FixedMachines(Ok(vec![busy, machine("node-2", false)]))),
            )],
            checks: vec![Sourced::new(
                "checks",
                Arc::new(FixedChecks(vec![check("web", true), check("db", false)])),
            )],
            vault: Some(Sourced::new("vault", Arc::new(RefusingVault))),
            ..Providers::default()
        };
        let apps = vec![AppEntry {
            place: None,
            name: "Wiki".to_string(),
            url: "https://wiki.example.com".to_string(),
            category: "docs".to_string(),
        }];
        let service = Service::new(providers, apps, Duration::from_millis(200));
        let i18n = paapeos_core::presentation::i18n::I18n::load().unwrap();
        let tx = screens::Texts {
            i18n: &i18n,
            lang: paapeos_core::presentation::i18n::Lang::En,
            site: "Lab",
            adapters: &[],
            caller: None,
            asker: &paapeos_core::people::NOBODY,
        };
        for module in Module::ALL {
            let screen = service.screen(module, &tx).await;
            let json = serde_json::to_string(&screen).expect("serializes");
            let back: Screen = serde_json::from_str(&json).expect("deserializes");
            assert_eq!(back, screen, "{}", module.slug());
        }
    }

    struct RefusingVault;

    #[async_trait]
    impl VaultProvider for RefusingVault {
        async fn status(&self) -> ProviderResult<VaultStatus> {
            Err(ProviderError::Unauthorized("vault: HTTP 401".to_string()))
        }
    }

    /// A cluster with scheduled jobs and claims, and a metrics system with
    /// a degraded pool and a failing disk.
    struct Lab;

    #[async_trait]
    impl ClusterProvider for Lab {
        async fn nodes(&self) -> ProviderResult<Vec<ClusterNode>> {
            Ok(Vec::new())
        }
        async fn workloads(&self) -> ProviderResult<Vec<Workload>> {
            Ok(Vec::new())
        }
        async fn exposed_apps(&self) -> ProviderResult<Vec<App>> {
            Ok(Vec::new())
        }
        async fn jobs(&self) -> ProviderResult<Jobs> {
            let job = |name: &str, success: &str, failure: Option<&str>| {
                paapeos_core::model::ScheduledJob {
                    namespace: "db".to_string(),
                    name: name.to_string(),
                    schedule: "0 3 * * *".to_string(),
                    suspended: false,
                    active: 0,
                    last_schedule: None,
                    last_success: Some(success.to_string()),
                    last_failure: failure.map(str::to_string),
                    labels: std::collections::BTreeMap::new(),
                }
            };
            Ok(Jobs {
                scheduled: vec![
                    job(
                        "backup",
                        "2026-01-01T03:00:00Z",
                        Some("2026-01-02T03:00:00Z"),
                    ),
                    job("vacuum", "2026-01-02T03:00:00Z", None),
                ],
                failed: vec![paapeos_core::model::FailedJob {
                    namespace: "web".to_string(),
                    name: "migrate".to_string(),
                    owner: None,
                    failed_at: None,
                    reason: Some("DeadlineExceeded".to_string()),
                }],
            })
        }
        async fn claims(&self) -> ProviderResult<Vec<VolumeClaim>> {
            Err(ProviderError::Unauthorized(
                "kubernetes: HTTP 403".to_string(),
            ))
        }
    }

    #[async_trait]
    impl MachineProvider for Lab {
        async fn machines(&self) -> ProviderResult<Vec<Machine>> {
            Ok(Vec::new())
        }
        async fn filesystems(&self) -> ProviderResult<Vec<Filesystem>> {
            Ok(Vec::new())
        }
        async fn pools(&self) -> ProviderResult<Vec<Pool>> {
            Ok(vec![Pool {
                machine: "nas".to_string(),
                name: "tank".to_string(),
                state: "degraded".to_string(),
                size_bytes: None,
                free_bytes: None,
            }])
        }
        async fn disks(&self) -> ProviderResult<Vec<Disk>> {
            Ok(vec![Disk {
                machine: "nas".to_string(),
                device: "sdb".to_string(),
                model: Some("Disk 8TB".to_string()),
                capacity_bytes: None,
                smart_passed: Some(false),
                temperature_celsius: None,
                reallocated_sectors: None,
                pending_sectors: None,
                power_on_hours: None,
                ..Disk::default()
            }])
        }
    }

    fn lab() -> Service {
        let providers = Providers {
            cluster: vec![Sourced::new("cluster", Arc::new(Lab))],
            machines: vec![Sourced::new("metrics", Arc::new(Lab))],
            ..Providers::default()
        };
        Service::new(providers, Vec::new(), Duration::from_millis(200))
    }

    #[tokio::test]
    async fn failing_jobs_and_storage_need_attention() {
        let service = lab();
        let overview = service.overview().await;
        let monitoring = service.monitoring().await;
        assert_eq!(monitoring.attention.len(), overview.attention.len());
        let titles: Vec<(AttentionKind, &str, Health)> = overview
            .attention
            .iter()
            .map(|item| (item.kind, item.title.as_str(), item.severity))
            .collect();
        assert!(titles.contains(&(AttentionKind::Job, "db/backup", Health::Degraded)));
        assert!(titles.contains(&(AttentionKind::Job, "web/migrate", Health::Degraded)));
        assert!(!titles.iter().any(|(_, title, _)| *title == "db/vacuum"));
        assert!(titles.contains(&(AttentionKind::Storage, "nas · tank", Health::Degraded)));
        assert!(titles.contains(&(AttentionKind::Storage, "nas · sdb", Health::Down)));
        assert_eq!(overview.health, Health::Down);
        assert!(monitoring
            .attention
            .iter()
            .any(|item| item.kind == AttentionKind::Job && item.title == "db/backup"));
    }

    #[tokio::test]
    async fn disks_above_fifty_five_ask_for_attention_and_above_sixty_fail() {
        let source = Arc::new(Disks::default());
        let disk = |device: &str, celsius: f64| Disk {
            machine: "nas".to_string(),
            device: device.to_string(),
            model: Some("Disk 8TB".to_string()),
            smart_passed: Some(true),
            temperature_celsius: Some(celsius),
            ..Disk::default()
        };
        *source.0.lock().unwrap() = Some(vec![
            disk("sdb", 52.0),
            disk("sdc", 56.0),
            disk("sdd", 61.0),
        ]);
        *source.1.lock().unwrap() = vec![machine("nas", true)];
        let providers = Providers {
            machines: vec![Sourced::new("metrics", source)],
            ..Providers::default()
        };
        let service = Service::new(providers, Vec::new(), Duration::from_millis(200));
        let overview = service.overview().await;
        let items: Vec<_> = overview
            .attention
            .iter()
            .filter(|item| item.kind == AttentionKind::Storage)
            .collect();
        assert_eq!(items.len(), 2, "a marked disk asks for nothing yet");
        let sdc = items
            .iter()
            .find(|item| item.title == "nas · sdc")
            .expect("the disk above 55 is listed");
        assert_eq!(sdc.severity, Health::Degraded);
        assert_eq!(sdc.detail, "Disk 8TB · 56 °C");
        let sdd = items
            .iter()
            .find(|item| item.title == "nas · sdd")
            .expect("the disk above 60 is listed");
        assert_eq!(sdd.severity, Health::Down);
        assert_eq!(sdd.detail, "Disk 8TB · 61 °C");
        assert_eq!(overview.health, Health::Down);
    }

    #[tokio::test]
    async fn what_a_provider_does_not_offer_is_not_configured() {
        let service = lab();
        let storage = service.storage().await;
        assert!(
            matches!(storage.claims, Section::Failed(ref e) if e.message.contains("403") && e.kind == FailureKind::Unauthorized)
        );
        assert_eq!(storage.pools.ready().map(Vec::len), Some(1));
        let network = service.network().await;
        assert!(matches!(network.load_balancers, Section::NotConfigured));
        assert!(matches!(network.ingresses, Section::NotConfigured));
        let infra = service.infra().await;
        assert_eq!(infra.jobs.ready().map(|jobs| jobs.scheduled.len()), Some(2));
    }

    /// A source of files whose root lists, or fails to.
    struct Root(bool);

    #[async_trait]
    impl paapeos_core::files::FileLibrary for Root {
        async fn item(
            &self,
            path: &paapeos_core::files::RelPath,
        ) -> ProviderResult<paapeos_core::files::Entry> {
            self.list(path, 0, 1).await?;
            Ok(paapeos_core::files::Entry::folder(path.clone(), None))
        }

        async fn view(
            &self,
            _path: &paapeos_core::files::RelPath,
            _view: &paapeos_core::files::View,
        ) -> ProviderResult<paapeos_core::files::Listing> {
            if self.0 {
                Ok(paapeos_core::files::Listing {
                    entries: Vec::new(),
                    total: 0,
                    truncated: false,
                    left_out: 0,
                })
            } else {
                Err(ProviderError::Unreachable("smb: connection refused".into()))
            }
        }

        async fn read(
            &self,
            _path: &paapeos_core::files::RelPath,
            _offset: u64,
            _length: usize,
        ) -> ProviderResult<paapeos_core::files::Chunk> {
            Err(ProviderError::NotFound("root: no files".into()))
        }
    }

    /// Issue 67: an `smb` share and a `folder` that list are no apps that do
    /// not answer; their state is whether their root lists.
    #[tokio::test]
    async fn sources_of_files_that_answer_need_nothing_and_are_no_apps() {
        use paapeos_core::files::{FileSource, Holder};
        let config = paapeos_core::config::Config::from_toml(
            "[[services]]\nid = \"family\"\nname = \"Family\"\nadapter = \"smb\"\nurl = \"smb://192.0.2.40/family\"\ntoken_file = \"/run/p\"\ncategory = \"files\"\n[services.options]\nuser = \"u\"\nreaders = [\"ana\", \"bruno\"]\n\
             [[services]]\nid = \"files-ana\"\nadapter = \"folder\"\ncategory = \"files\"\n[services.options]\npath = \"/srv/files/ana\"\nperson = \"ana\"\n\
             [[services]]\nid = \"broken\"\nadapter = \"smb\"\nurl = \"smb://192.0.2.41/broken\"\ntoken_file = \"/run/p\"\n[services.options]\nuser = \"u\"\nperson = \"ana\"\n",
        )
        .expect("valid configuration");
        let source = |id: &str, answers: bool| FileSource {
            service: id.to_string(),
            name: id.to_string(),
            holder: Holder::Person("ana".into()),
            library: Arc::new(Root(answers)),
            writing: None,
        };
        let providers = Providers {
            // What the HTTP prober says of an address it cannot speak to.
            prober: Some(Arc::new(DownProber)),
            files: vec![
                source("family", true),
                source("files-ana", true),
                source("broken", false),
            ],
            ..Providers::default()
        };
        let registry = config
            .services
            .iter()
            .map(|entry| ServiceInfo {
                place: None,
                id: entry.id.clone(),
                name: entry.display_name().to_string(),
                adapter: entry.adapter.clone(),
                capabilities: vec![Capability::Files],
                modules: paapeos_core::service::modules_of(&[Capability::Files]),
                health_url: entry.health_url(),
                url_is_page: true,
                url: entry.url.clone(),
                runs_on: None,
            })
            .collect();
        let service = Service::new(
            providers,
            config.declared_apps(),
            Duration::from_millis(200),
        )
        .with_services(registry);
        let overview = service.overview().await;
        assert!(
            overview.attention.is_empty(),
            "nothing needs attention: {:?}",
            overview.attention
        );
        assert_eq!(overview.health, Health::Up);
        assert!(
            !matches!(&overview.apps, Section::Ready(apps) if !apps.is_empty()),
            "a source of files is no app: {:?}",
            overview.apps
        );
        let health: Vec<(String, Health)> = service
            .services()
            .await
            .into_iter()
            .map(|status| (status.service.id, status.health))
            .collect();
        assert_eq!(
            health,
            vec![
                ("family".to_string(), Health::Up),
                ("files-ana".to_string(), Health::Up),
                ("broken".to_string(), Health::Down),
            ]
        );
    }
}
