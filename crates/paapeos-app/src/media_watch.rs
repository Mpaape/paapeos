//! "Watch" (ADR 62): the media server's own application, on the device in
//! front of the person or on another one, is told to play a title.
//!
//! A device about to open that application asks first: its page stops while
//! the application is in front, so the server does the waiting. It looks for
//! the player that appears, starts the title on it once, and keeps what came
//! of it for the device to read when it is back.

use crate::actions::operations::Operations;
use crate::{ActionError, Admission, Service};
use futures::future::join_all;
use paapeos_core::api::actions::{Operation, OperationState};
use paapeos_core::events::EventKind;
use paapeos_core::media_players::{Player, PlayerApp, PLATFORMS};
use paapeos_core::model::{time, AuditEvent, AuditOutcome, Principal};
use paapeos_core::people::Asker;
use paapeos_core::ports::{AuditLog, EventSink, MediaProvider, ProviderError, ProviderResult};
use paapeos_core::service::Capability;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The action's name in the audit log.
pub const WATCH_ACTION: &str = "media.watch";
/// Most watches kept; the oldest goes first.
const KEPT_MAX: usize = 64;
/// How long a watch is kept.
const KEPT: Duration = Duration::from_secs(600);
/// How long a player is given to start a title, when the time for one answer
/// of a service is shorter: the media server waits for the player's own
/// answer. A television gives up on this server after 12 s.
const STARTS_WITHIN: Duration = Duration::from_secs(10);
/// Most characters of an item's or a player's id.
const ID_MAX: usize = 200;

/// How long the server looks for the player of a device that is opening its
/// application.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wait {
    /// Time between two looks; the first look waits too.
    pub interval: Duration,
    /// When a player that was there before the request is taken for the
    /// device that asked. Until then only one that appears is: another
    /// television of the house may be the only one listed at first.
    pub settle: Duration,
    /// When it stops looking.
    pub deadline: Duration,
}

impl Default for Wait {
    /// A look every second for 25 s; a player already there after 10 s.
    fn default() -> Wait {
        Wait {
            interval: Duration::from_secs(1),
            settle: Duration::from_secs(10),
            deadline: Duration::from_secs(25),
        }
    }
}

/// The players of every media source, and its applications.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlayerSources {
    /// One for each source with a catalogue.
    pub sources: Vec<PlayerSource>,
}

/// What can play for one source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlayerSource {
    /// The source's id, as the catalogue gives it.
    pub id: String,
    /// Its name.
    pub name: String,
    /// The players there now.
    pub players: Vec<Player>,
    /// Its application on each kind of device.
    pub apps: Vec<PlayerApp>,
    /// Why the players could not be read.
    pub error: Option<String>,
}

/// What a caller asks to watch, and where.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct WatchRequest {
    /// The title, by its id in the source's catalogue.
    pub item: String,
    /// The player: required for another device; for the caller's own, the one
    /// it remembers.
    #[serde(default)]
    pub player: Option<String>,
    /// Whether the player is the caller's own device.
    #[serde(default)]
    pub own: bool,
    /// The caller's own kind of device, one of [`PLATFORMS`].
    #[serde(default)]
    pub platform: Option<String>,
    /// Whether to go on from where the title was left.
    #[serde(default = "resumes")]
    pub resume: bool,
}

fn resumes() -> bool {
    true
}

/// Where a watch stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum WatchState {
    /// The server looks for the player.
    Waiting,
    /// The player accepted the title.
    Playing,
    /// No player was found: the person chooses in the application.
    Open,
    /// The title was not started.
    Failed,
}

/// Why a watch ended without playing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WatchReason {
    /// No player appeared.
    NoPlayer,
    /// More than one could be the caller's.
    Several,
    /// The player did not take the title.
    Refused,
    /// The media server could not be asked.
    Unreachable,
}

/// The player that took a title.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Playing {
    /// Its id, to remember.
    pub id: String,
    /// Its name.
    pub name: String,
}

/// What a request to watch answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WatchAnswer {
    /// The watch's id, to read where it stands.
    pub watch: String,
    /// Where it stands now.
    pub state: WatchState,
    /// What to open on the caller's own device.
    pub app: Option<PlayerApp>,
    /// The player, when it took the title at once.
    pub player: Option<Playing>,
    /// How long the server looks for the player, in seconds.
    pub wait_secs: u64,
    /// Why, when it failed at once.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<WatchReason>,
}

/// Where a watch stands, for whoever asked for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WatchStatus {
    /// Its state.
    pub state: WatchState,
    /// The player that took the title.
    pub player: Option<Playing>,
    /// Why it did not play.
    pub reason: Option<WatchReason>,
    /// The players to choose from, when there are several.
    pub players: Vec<Player>,
}

impl WatchStatus {
    fn waiting() -> WatchStatus {
        WatchStatus {
            state: WatchState::Waiting,
            player: None,
            reason: None,
            players: Vec::new(),
        }
    }

    fn playing(player: Player) -> WatchStatus {
        WatchStatus {
            state: WatchState::Playing,
            player: Some(Playing {
                id: player.id,
                name: player.name,
            }),
            ..WatchStatus::waiting()
        }
    }

    fn ended(state: WatchState, reason: WatchReason, players: Vec<Player>) -> WatchStatus {
        WatchStatus {
            state,
            reason: Some(reason),
            players,
            player: None,
        }
    }
}

/// Why nothing was asked of a player.
#[derive(Debug)]
pub enum WatchError {
    /// Not signed in, not a live device, or not allowed to act on another.
    Forbidden,
    /// The request breaks a rule, in words.
    Invalid(&'static str),
    /// The caller has no such source.
    Missing,
    /// The source has no players to command.
    Unsupported,
    /// The source could not be asked.
    Upstream(ProviderError),
    /// The caller was throttled, or the audit log could not be written.
    Action(ActionError),
}

/// Which player a request means, among those there now.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Pick {
    One(Player),
    Several(Vec<Player>),
    Nobody,
}

/// Chooses the player: the one asked for (`want`), when it is there, takes
/// commands and is not known to be another kind of device; else, for a
/// caller on `platform`, the one that appeared since `before`; else the only
/// one of that platform. Without a platform only the one asked for will do:
/// a title for one room never starts in another.
fn pick(before: &[Player], now: &[Player], want: Option<&str>, platform: Option<&str>) -> Pick {
    let asked = now.iter().find(|player| {
        player.controllable
            && Some(player.id.as_str()) == want
            && (platform.is_none()
                || player.platform.is_none()
                || player.platform.as_deref() == platform)
    });
    if let Some(player) = asked {
        return Pick::One(player.clone());
    }
    let Some(platform) = platform else {
        return Pick::Nobody;
    };
    let fitting: Vec<&Player> = now
        .iter()
        .filter(|player| player.controllable && player.platform.as_deref() == Some(platform))
        .collect();
    let appeared: Vec<&Player> = fitting
        .iter()
        .copied()
        .filter(|player| !holds(before, &player.id))
        .collect();
    let candidates = if appeared.is_empty() {
        fitting
    } else {
        appeared
    };
    match candidates.as_slice() {
        [] => Pick::Nobody,
        [one] => Pick::One((*one).clone()),
        several => Pick::Several(several.iter().map(|player| (*player).clone()).collect()),
    }
}

fn holds(players: &[Player], id: &str) -> bool {
    players.iter().any(|player| player.id == id)
}

/// Whether `id` may be handed to a provider at all.
fn plain(id: &str) -> bool {
    !id.is_empty() && id.chars().count() <= ID_MAX && !id.chars().any(char::is_control)
}

/// `id` as the audit log quotes it.
fn quoted(id: &str) -> String {
    id.escape_default().take(80).collect()
}

struct Kept {
    id: String,
    asker: String,
    /// The device that asked for itself: it alone reads the watch.
    device: Option<String>,
    /// The device the title is for; a newer request for it replaces this one.
    place: String,
    since: Instant,
    status: WatchStatus,
}

/// The watches of the last minutes, in memory.
#[derive(Default)]
pub(crate) struct Watches {
    kept: Mutex<VecDeque<Kept>>,
}

impl Watches {
    fn lock(&self) -> std::sync::MutexGuard<'_, VecDeque<Kept>> {
        let mut kept = self
            .kept
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        kept.retain(|watch| watch.since.elapsed() < KEPT);
        kept
    }

    /// Keeps a new watch, in the place of what still waits for the same
    /// device: two titles must not race for one player.
    fn add(&self, asker: &str, device: Option<&str>, place: String) -> ProviderResult<String> {
        let mut bytes = [0u8; 8];
        getrandom::fill(&mut bytes)
            .map_err(|_| ProviderError::Unreachable("no randomness for an id".into()))?;
        let id = bytes
            .iter()
            .fold("w_".to_string(), |id, byte| format!("{id}{byte:02x}"));
        let mut kept = self.lock();
        kept.retain(|watch| watch.place != place || watch.status.state != WatchState::Waiting);
        while kept.len() >= KEPT_MAX {
            kept.pop_front();
        }
        kept.push_back(Kept {
            id: id.clone(),
            asker: asker.to_string(),
            device: device.map(str::to_string),
            place,
            since: Instant::now(),
            status: WatchStatus::waiting(),
        });
        Ok(id)
    }

    fn set(&self, id: &str, status: WatchStatus) {
        if let Some(watch) = self.lock().iter_mut().find(|watch| watch.id == id) {
            watch.status = status;
        }
    }

    fn get(&self, id: &str) -> Option<WatchStatus> {
        self.lock()
            .iter()
            .find(|watch| watch.id == id)
            .map(|watch| watch.status.clone())
    }

    fn read(&self, id: &str, asker: &str, device: Option<&str>) -> Option<WatchStatus> {
        self.lock()
            .iter()
            .find(|watch| {
                watch.id == id
                    && watch.asker == asker
                    && (watch.device.is_none() || watch.device.as_deref() == device)
            })
            .map(|watch| watch.status.clone())
    }
}

/// Writes down what comes of one request, during it and after it.
struct Record {
    audit: Arc<dyn AuditLog>,
    events: Option<Arc<dyn EventSink>>,
    actor: String,
    target: String,
}

impl Record {
    async fn write(&self, outcome: AuditOutcome) -> Result<(), WatchError> {
        let event = AuditEvent {
            id: String::new(),
            via: None,
            reason: None,
            actor: self.actor.clone(),
            at: time::rfc3339(time::now_unix()),
            action: WATCH_ACTION.into(),
            target: self.target.clone(),
            operation: None,
            outcome: outcome.clone(),
        };
        self.audit.record(event).await.map_err(|_| {
            WatchError::Action(ActionError::NotAudited(
                "media watch audit unavailable".into(),
            ))
        })?;
        if let Some(events) = &self.events {
            let _ = events
                .publish(EventKind::ActionRan {
                    action: WATCH_ACTION.into(),
                    target: self.target.clone(),
                    actor: self.actor.clone(),
                    outcome,
                })
                .await;
        }
        Ok(())
    }

    async fn refuse(&self, reason: &str, error: WatchError) -> WatchError {
        match self.write(AuditOutcome::Refused(reason.into())).await {
            Ok(()) => error,
            Err(unaudited) => unaudited,
        }
    }
}

/// One title for one device, from the request to its end.
struct Attempt {
    provider: Arc<dyn MediaProvider>,
    record: Record,
    watches: Arc<Watches>,
    watch: String,
    request: WatchRequest,
    wait: Wait,
    limit: Duration,
}

impl Attempt {
    async fn players(&self) -> ProviderResult<Vec<Player>> {
        timely(self.limit, self.provider.players()).await
    }

    fn pick(&self, before: &[Player], now: &[Player]) -> Pick {
        let platform = self
            .request
            .platform
            .as_deref()
            .filter(|_| self.request.own);
        pick(before, now, self.request.player.as_deref(), platform)
    }

    /// Starts the title on `player`, and ends the watch either way: it is
    /// tried once.
    async fn play(&self, player: Player) -> (WatchStatus, Result<(), WatchError>) {
        let started = self
            .provider
            .play_on(&player.id, &self.request.item, self.request.resume);
        let (status, outcome) = match timely(self.limit.max(STARTS_WITHIN), started).await {
            Ok(()) => (WatchStatus::playing(player), AuditOutcome::Succeeded),
            Err(error) => {
                let reason = match error {
                    ProviderError::Timeout(_) | ProviderError::Unreachable(_) => {
                        WatchReason::Unreachable
                    }
                    _ => WatchReason::Refused,
                };
                (
                    WatchStatus::ended(WatchState::Failed, reason, Vec::new()),
                    AuditOutcome::Failed(error.to_string()),
                )
            }
        };
        let audited = self.end(status.clone(), outcome).await;
        (status, audited)
    }

    async fn end(&self, status: WatchStatus, outcome: AuditOutcome) -> Result<(), WatchError> {
        self.watches.set(&self.watch, status);
        self.record.write(outcome).await
    }

    /// Looks for the player until it is there or the time is over. Nobody
    /// is left to tell when the end cannot be audited.
    async fn wait(self, before: Vec<Player>) {
        let started = Instant::now();
        let mut seen = None;
        loop {
            tokio::time::sleep(self.wait.interval).await;
            let looked = self.players().await;
            if self.watches.get(&self.watch).is_none() {
                let replaced = "replaced by a newer request".to_string();
                let _ = self.record.write(AuditOutcome::Failed(replaced)).await;
                return;
            }
            let over = started.elapsed() >= self.wait.deadline;
            if let Ok(now) = looked {
                let found = self.pick(&before, &now);
                if let Pick::One(player) = &found {
                    let sure = self.request.player.as_deref() == Some(player.id.as_str())
                        || !holds(&before, &player.id)
                        || started.elapsed() >= self.wait.settle;
                    if sure {
                        let _ = self.play(player.clone()).await;
                        return;
                    }
                }
                seen = Some(found);
            }
            if over {
                let (status, why) = match seen {
                    None => (
                        WatchStatus::ended(
                            WatchState::Failed,
                            WatchReason::Unreachable,
                            Vec::new(),
                        ),
                        "the players could not be read",
                    ),
                    Some(Pick::Several(players)) => (
                        WatchStatus::ended(WatchState::Open, WatchReason::Several, players),
                        "several players could be the one that asked",
                    ),
                    Some(_) => (
                        WatchStatus::ended(WatchState::Open, WatchReason::NoPlayer, Vec::new()),
                        "no player appeared in time",
                    ),
                };
                let _ = self.end(status, AuditOutcome::Failed(why.into())).await;
                return;
            }
        }
    }
}

async fn timely<T>(
    limit: Duration,
    work: impl std::future::Future<Output = ProviderResult<T>>,
) -> ProviderResult<T> {
    tokio::time::timeout(limit, work)
        .await
        .unwrap_or_else(|_| Err(ProviderError::Timeout("the media server timed out".into())))
}

impl Service {
    /// With `wait` for a device's player, instead of [`Wait::default`].
    #[must_use]
    pub fn with_watch_wait(mut self, wait: Wait) -> Service {
        self.watch_wait = wait;
        self
    }

    /// The players and the applications of every source the caller browses.
    ///
    /// # Errors
    ///
    /// As [`Service::media_catalog`]: who did not sign in is refused.
    pub async fn media_players(&self, asker: &Asker) -> ProviderResult<PlayerSources> {
        self.allowed(asker)?;
        let sources = self.providers.media.iter().filter_map(|provider| {
            let id = provider.catalog_id()?.to_owned();
            Some(async move {
                let (players, error) = match timely(self.limit, provider.players()).await {
                    Ok(players) => (players, None),
                    // A source without players, not one that failed.
                    Err(ProviderError::Unsupported(_)) => (Vec::new(), None),
                    Err(error) => (Vec::new(), Some(error.to_string())),
                };
                PlayerSource {
                    id,
                    name: provider.name(),
                    players,
                    apps: provider.player_apps(),
                    error,
                }
            })
        });
        Ok(PlayerSources {
            sources: join_all(sources).await,
        })
    }

    /// Starts `request` on a player of `source`: at once when it is there,
    /// else as soon as it appears, within [`Wait::deadline`]. Only the
    /// authentication layer may supply `device`, a verified live session.
    ///
    /// # Errors
    ///
    /// Refused, invalid, throttled, an unknown source, a source without
    /// players or out of reach, or audit failure.
    pub async fn media_watch(
        &self,
        asker: &Asker,
        device: Option<&str>,
        source: &str,
        request: WatchRequest,
    ) -> Result<WatchAnswer, WatchError> {
        let who = asker.principal().ok_or(WatchError::Forbidden)?;
        let Some(audit) = &self.audit_log else {
            return Err(WatchError::Action(ActionError::NotAudited(
                "media watch audit unavailable".into(),
            )));
        };
        let place = request.player.as_deref().map_or("own".into(), quoted);
        let record = Record {
            audit: audit.clone(),
            events: self.events.clone(),
            actor: who.name.clone(),
            target: format!("{} {} -> {place}", quoted(source), quoted(&request.item)),
        };
        match self
            .throttle
            .admit(&who.name, self.action_limit, Instant::now())
        {
            Admission::Allowed => {}
            Admission::FirstOver(retry_after) => {
                let over = WatchError::Action(ActionError::TooMany { retry_after });
                return Err(record.refuse("request limit exceeded", over).await);
            }
            Admission::Over(retry_after) => {
                return Err(WatchError::Action(ActionError::TooMany { retry_after }))
            }
        }
        let provider = self
            .providers
            .media
            .iter()
            .find(|provider| provider.catalog_id() == Some(source));
        if let Err(reason) = self.may_watch(asker, who, device, &request, provider) {
            return Err(record.refuse(reason, WatchError::Forbidden).await);
        }
        if let Err(reason) = valid(&request) {
            return Err(record.refuse(reason, WatchError::Invalid(reason)).await);
        }
        let Some(provider) = provider else {
            return Err(record.refuse("unknown source", WatchError::Missing).await);
        };
        record.write(AuditOutcome::Requested).await?;
        let before = match timely(self.limit, provider.players()).await {
            Ok(players) => players,
            Err(error) => {
                record
                    .write(AuditOutcome::Failed(error.to_string()))
                    .await?;
                return Err(match error {
                    ProviderError::Unsupported(_) => WatchError::Unsupported,
                    error => WatchError::Upstream(error),
                });
            }
        };
        let own = device.filter(|_| request.own);
        let place = match (own, request.player.as_deref()) {
            (Some(device), _) => format!("device {device}"),
            (None, player) => format!("player {source} {}", player.unwrap_or_default()),
        };
        let watch = self
            .watches
            .add(&who.name, own, place)
            .map_err(WatchError::Upstream)?;
        let app = request.platform.as_deref().filter(|_| request.own);
        let mut answer = WatchAnswer {
            watch: watch.clone(),
            state: WatchState::Waiting,
            app: provider
                .player_apps()
                .into_iter()
                .find(|one| Some(one.platform.as_str()) == app),
            player: None,
            wait_secs: self.watch_wait.deadline.as_secs(),
            reason: None,
        };
        let attempt = Attempt {
            provider: provider.provider.clone(),
            record,
            watches: self.watches.clone(),
            watch,
            request,
            wait: self.watch_wait,
            limit: self.limit,
        };
        // Only the player that was named is known to be the one at once.
        if let Pick::One(player) = attempt.pick(&before, &before) {
            if attempt.request.player.as_deref() == Some(player.id.as_str()) {
                let (status, audited) = attempt.play(player).await;
                audited?;
                answer.state = status.state;
                answer.player = status.player;
                answer.reason = status.reason;
                answer.wait_secs = 0;
                return Ok(answer);
            }
        }
        // The end is audited as the request that asked for it: the same
        // front end, reason and operation (ADR 22, ADR 23).
        let context = crate::audit::current();
        let operation = crate::actions::operation_now();
        tokio::spawn(async move {
            let wait = async move {
                match operation {
                    Some(id) => crate::actions::within(&id, attempt.wait(before)).await,
                    None => attempt.wait(before).await,
                }
            };
            match context {
                Some(context) => crate::audit::within(context, wait).await,
                None => wait.await,
            }
        });
        Ok(answer)
    }

    /// What [`Service::media_watch`] would do with `request` for another
    /// device: why it would refuse it, or whether the player is there now.
    /// It plays and records nothing.
    pub(crate) async fn would_watch(
        &self,
        asker: &Asker,
        source: &str,
        request: &WatchRequest,
    ) -> Result<bool, WatchError> {
        let who = asker.principal().ok_or(WatchError::Forbidden)?;
        let provider = self
            .providers
            .media
            .iter()
            .find(|provider| provider.catalog_id() == Some(source));
        self.may_watch(asker, who, None, request, provider)
            .map_err(|_| WatchError::Forbidden)?;
        valid(request).map_err(WatchError::Invalid)?;
        let provider = provider.ok_or(WatchError::Missing)?;
        match timely(self.limit, provider.players()).await {
            Ok(players) => Ok(players
                .iter()
                .any(|player| request.player.as_deref() == Some(player.id.as_str()))),
            Err(ProviderError::Unsupported(_)) => Err(WatchError::Unsupported),
            Err(error) => Err(WatchError::Upstream(error)),
        }
    }

    /// Whether the caller may watch there; the reason when not.
    fn may_watch(
        &self,
        asker: &Asker,
        who: &Principal,
        device: Option<&str>,
        request: &WatchRequest,
        provider: Option<&paapeos_core::ports::Sourced<dyn MediaProvider>>,
    ) -> Result<(), &'static str> {
        if request.own {
            if device.is_none() {
                return Err("not a live device session");
            }
            return self.allowed(asker).map_err(|_| "browsing not granted");
        }
        let source = provider.map(|provider| provider.source.as_str());
        if !who.role.may_act()
            && !source.is_some_and(|id| self.granted_to_act(id, Capability::Media))
        {
            return Err("acting on another device not granted");
        }
        if source.is_some_and(|id| !self.operates(id, Capability::Media)) {
            return Err("source granted for reading");
        }
        Ok(())
    }

    /// Where the watch `id` stands, for the caller that asked for it: on the
    /// same device, when it was for that device. Anybody else gets `None`.
    #[must_use]
    pub fn media_watch_status(
        &self,
        asker: &Asker,
        device: Option<&str>,
        id: &str,
    ) -> Option<WatchStatus> {
        self.watches.read(id, &asker.principal()?.name, device)
    }

    /// Moves `operation`, which started the watch `id`, to its end.
    pub(crate) fn follow_watch(&self, operation: &Operation, id: String) {
        let (watches, wait) = (self.watches.clone(), self.watch_wait);
        let operations: Arc<Operations> = self.operations.clone();
        let operation = operation.id.clone();
        tokio::spawn(async move {
            let (state, detail) = loop {
                tokio::time::sleep(wait.interval).await;
                let Some(status) = watches.get(&id) else {
                    break (OperationState::Failed, "replaced by a newer request");
                };
                if let Some(end) = outcome_of(status.state, status.reason) {
                    break end;
                }
            };
            operations.set(
                &operation,
                state,
                Some(detail.to_string()),
                None,
                time::now_unix(),
            );
        });
    }
}

/// How the operation of a watch in this state ended, once it has.
pub(crate) fn outcome_of(
    state: WatchState,
    reason: Option<WatchReason>,
) -> Option<(OperationState, &'static str)> {
    let detail = match (state, reason) {
        (WatchState::Waiting, _) => return None,
        (WatchState::Playing, _) => {
            return Some((OperationState::Succeeded, "the player took the title"))
        }
        (_, Some(WatchReason::Refused)) => "the player did not take the title",
        (_, Some(WatchReason::Unreachable)) => "the media server or the player did not answer",
        _ => "the player did not appear in time",
    };
    Some((OperationState::Failed, detail))
}

fn valid(request: &WatchRequest) -> Result<(), &'static str> {
    if !plain(&request.item) {
        return Err("invalid item");
    }
    match &request.player {
        Some(player) if !plain(player) => return Err("invalid player"),
        None if !request.own => return Err("name the player to watch on"),
        _ => {}
    }
    let known = |platform: &String| PLATFORMS.contains(&platform.as_str());
    if request.own && !request.platform.as_ref().is_some_and(known) {
        return Err("name this device's platform");
    }
    Ok(())
}

#[cfg(test)]
mod tests;
