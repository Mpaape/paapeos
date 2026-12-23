//! "Watch" (ADR 62): the media server's own application, on the device in
//! front of the person or on another one, is told to play a title.
//!
//! A device about to open that application asks first: its page stops while
//! the application is in front, so the server does the waiting. It looks for
//! the player that appears, starts the title on it, asks the media server
//! whether it plays, and keeps what came of it for the device to read when it
//! is back.

use crate::actions::operations::Operations;
use crate::{ActionError, Admission, Service};
use futures::future::join_all;
use paapeos_core::api::actions::{Operation, OperationState};
use paapeos_core::events::EventKind;
use paapeos_core::media_players::{Player, PlayerApp, PLATFORMS};
use paapeos_core::model::{time, AuditEvent, AuditOutcome, Principal};
use paapeos_core::people::Asker;
use paapeos_core::ports::{AuditLog, EventSink, MediaProvider, ProviderError, ProviderResult};
use paapeos_core::presentation::i18n::{I18n, Lang};
use paapeos_core::service::Capability;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::oneshot;

/// The action's name in the audit log.
pub const WATCH_ACTION: &str = "media.watch";
/// Most watches kept; the oldest goes first.
const KEPT_MAX: usize = 64;
/// How long a watch is kept.
const KEPT: Duration = Duration::from_secs(600);
/// How long a player is given to start a title, when the time for one answer
/// of a service is shorter: the media server waits for the player's own
/// answer.
const STARTS_WITHIN: Duration = Duration::from_secs(10);
/// How long a request waits to say at once that it was refused. After it the
/// watch goes on alone: a device must open its application meanwhile, and a
/// player whose application is closed answers nothing until then.
const SAID_WITHIN: Duration = Duration::from_secs(3);
/// Most commands of one watch.
const COMMANDS_MAX: usize = 3;
/// Most characters of an item's or a player's id.
const ID_MAX: usize = 200;

/// How long the server looks for the player of a device that is opening its
/// application, and for the title on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wait {
    /// Time between two looks; the first look waits too.
    pub interval: Duration,
    /// How long a player that took the command is given to show a session on
    /// the title.
    pub confirm: Duration,
    /// When it stops looking, and sends no other command.
    pub deadline: Duration,
}

impl Default for Wait {
    /// A look every second for 25 s, and 10 s for the title to play.
    fn default() -> Wait {
        Wait {
            interval: Duration::from_secs(1),
            confirm: Duration::from_secs(10),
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
    /// What that application is called on a device, when the source says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub application: Option<String>,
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
    /// The server looks for the player, or for the title on it.
    Waiting,
    /// The player has a session on the title.
    Playing,
    /// No player was found, or it plays nothing: the person chooses in the
    /// application.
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
    /// No player is known to be the caller's: it says which one is.
    Several,
    /// The player took the command and showed no session on the title.
    Unconfirmed,
    /// The player did not take the title.
    Refused,
    /// The media server could not be asked.
    Unreachable,
}

/// The player a watch is about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Playing {
    /// Its id, to remember once it plays.
    pub id: String,
    /// Its name.
    pub name: String,
    /// The application's own name.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub product: String,
}

impl From<Player> for Playing {
    fn from(player: Player) -> Playing {
        Playing {
            id: player.id,
            name: player.name,
            product: player.product,
        }
    }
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
    /// The player that was named, when it is there.
    pub player: Option<Playing>,
    /// How long the server looks for the player, in seconds; 0 when the watch
    /// ended at once.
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
    /// The player the title was sent to, once there is one. It plays only
    /// when the state says so.
    pub player: Option<Playing>,
    /// Why it did not play.
    pub reason: Option<WatchReason>,
    /// The players to choose from, when there are several.
    pub players: Vec<Player>,
    /// Whether it was asked to go on from where the title was left.
    pub resume: bool,
}

impl WatchStatus {
    fn waiting(player: Option<Player>, resume: bool) -> WatchStatus {
        WatchStatus {
            state: WatchState::Waiting,
            player: player.map(Playing::from),
            reason: None,
            players: Vec::new(),
            resume,
        }
    }

    fn playing(player: Player, resume: bool) -> WatchStatus {
        WatchStatus {
            state: WatchState::Playing,
            ..WatchStatus::waiting(Some(player), resume)
        }
    }

    /// What a person reads of a title sent to another device, in `lang`.
    #[must_use]
    pub fn sentence(&self, lang: Lang) -> String {
        let key = match (self.state, self.reason, &self.player) {
            (WatchState::Waiting, _, Some(_)) => "media.watch.looking",
            (WatchState::Waiting, _, None) => "media.watch.looking_unnamed",
            (WatchState::Playing, ..) => "media.watch.playing",
            (WatchState::Open, Some(WatchReason::Unconfirmed), Some(player)) => {
                if player.product.is_empty() {
                    "media.watch.open_unnamed"
                } else {
                    "media.watch.open"
                }
            }
            (WatchState::Open, ..) => "media.watch.gone",
            (WatchState::Failed, Some(WatchReason::Refused), Some(_)) => "media.watch.refused",
            (WatchState::Failed, _, Some(_)) => "media.watch.silent",
            (WatchState::Failed, _, None) => "media.watch.unreachable",
        };
        let text = text_of(lang, key);
        match &self.player {
            Some(player) => text
                .replace("{application}", &player.product)
                .replace("{player}", &player.name),
            None => text.to_owned(),
        }
    }
}

/// The text `key` in `lang`.
pub(crate) fn text_of(lang: Lang, key: &'static str) -> &'static str {
    static TEXTS: LazyLock<Option<I18n>> = LazyLock::new(|| I18n::load().ok());
    TEXTS.as_ref().map_or(key, |texts| texts.t(lang, key))
}

impl WatchAnswer {
    /// The watch as it stood when it was answered, asked with `resume`.
    pub(crate) fn status(&self, resume: bool) -> WatchStatus {
        WatchStatus {
            state: self.state,
            player: self.player.clone(),
            reason: self.reason,
            players: Vec::new(),
            resume,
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
    /// This one, which was named or appeared.
    One(Player),
    /// None by itself: the person says which of these is theirs.
    Ask(Vec<Player>),
    Nobody,
}

/// Chooses the player: the one asked for (`want`), when it is there, takes
/// commands and is not known to be another kind of device; else, for a
/// caller on `platform`, the one that appeared since `before`. One that was
/// there before and was not named is only ever a question, even alone: it may
/// be in another room, and no time that passes says otherwise. Without a
/// platform only the one asked for will do.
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
    let (old, appeared): (Vec<Player>, Vec<Player>) = now
        .iter()
        .filter(|player| player.controllable && player.platform.as_deref() == Some(platform))
        .cloned()
        .partition(|player| holds(before, &player.id));
    match (appeared.as_slice(), old.is_empty()) {
        ([one], _) => Pick::One(one.clone()),
        ([], true) => Pick::Nobody,
        ([], false) => Pick::Ask(old),
        _ => Pick::Ask(appeared),
    }
}

/// Why a command that failed did.
fn reason_of(error: &ProviderError) -> WatchReason {
    match error {
        ProviderError::Timeout(_) | ProviderError::Unreachable(_) => WatchReason::Unreachable,
        _ => WatchReason::Refused,
    }
}

/// How a watch that did not play ends, and why in the audit log's words:
/// from what became of its commands (`Ok` is one the player took), and what
/// the last look that was answered found (`None` when none was).
fn end_of(
    own: bool,
    commands: &[ProviderResult<()>],
    seen: Option<Pick>,
) -> (WatchState, WatchReason, Vec<Player>, String) {
    let end = |state, reason, why: &str| (state, reason, Vec::new(), why.to_string());
    let Some(last) = commands.last() else {
        return match seen {
            None => end(
                WatchState::Failed,
                WatchReason::Unreachable,
                "the players could not be read",
            ),
            Some(Pick::Ask(players)) => (
                WatchState::Open,
                WatchReason::Several,
                players,
                "no player is known to be the one that asked".into(),
            ),
            Some(_) => end(
                WatchState::Open,
                WatchReason::NoPlayer,
                "no player appeared in time",
            ),
        };
    };
    if commands.iter().any(Result::is_ok) {
        return end(
            WatchState::Open,
            WatchReason::Unconfirmed,
            "the player took the command and nothing played",
        );
    }
    let why = last
        .as_ref()
        .err()
        .map_or_else(String::new, ToString::to_string);
    let refused = |command: &ProviderResult<()>| matches!(command, Err(error) if reason_of(error) == WatchReason::Refused);
    if commands.iter().all(refused) {
        end(WatchState::Failed, WatchReason::Refused, &why)
    } else if own && seen.is_some() {
        // The media server answers, and the device opened the application.
        end(WatchState::Open, WatchReason::Unconfirmed, &why)
    } else {
        end(WatchState::Failed, WatchReason::Unreachable, &why)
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
    source: String,
    item: String,
    since: Instant,
    status: WatchStatus,
}

/// The watches of the last minutes, in memory.
#[derive(Default)]
pub(crate) struct Watches {
    kept: Mutex<VecDeque<Kept>>,
}

impl Kept {
    /// Whether this caller may read it.
    fn readable(&self, asker: &str, device: Option<&str>) -> bool {
        self.asker == asker && (self.device.is_none() || self.device.as_deref() == device)
    }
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
    fn add(
        &self,
        asker: &str,
        device: Option<&str>,
        place: String,
        source: &str,
        request: &WatchRequest,
    ) -> ProviderResult<String> {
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
            source: source.to_string(),
            item: request.item.clone(),
            since: Instant::now(),
            status: WatchStatus::waiting(None, request.resume),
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
            .find(|watch| watch.id == id && watch.readable(asker, device))
            .map(|watch| watch.status.clone())
    }

    fn latest(&self, asker: &str, source: &str, item: &str) -> Option<WatchStatus> {
        self.lock()
            .iter()
            .rev()
            .find(|watch| {
                watch.source == source && watch.item == item && watch.readable(asker, None)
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

    /// Tells `player` to start the title.
    async fn command(&self, player: &Player) -> ProviderResult<()> {
        let started = self
            .provider
            .play_on(&player.id, &self.request.item, self.request.resume);
        timely(self.limit.max(STARTS_WITHIN), started).await
    }

    /// Whether the title plays on `player` within [`Wait::confirm`]; `None`
    /// when a newer request took this one's place. A source that does not say
    /// what plays leaves the command's own answer.
    async fn confirmed(&self, player: &Player) -> Option<bool> {
        let told = tokio::time::Instant::now();
        loop {
            if self.replaced().await {
                return None;
            }
            let left = self.wait.confirm.saturating_sub(told.elapsed());
            let limit = self.limit.min(left.max(self.wait.interval));
            let asked = self.provider.plays(&player.id, &self.request.item);
            match timely(limit, asked).await {
                Ok(true) | Err(ProviderError::Unsupported(_)) => return Some(true),
                // One failed answer says nothing: the next may.
                Ok(false) | Err(_) => {}
            }
            if told.elapsed() >= self.wait.confirm {
                return Some(false);
            }
            tokio::time::sleep(self.wait.interval).await;
        }
    }

    /// Whether a newer request took this one's place; written down when so.
    async fn replaced(&self) -> bool {
        let gone = self.watches.get(&self.watch).is_none();
        if gone {
            let why = "replaced by a newer request".to_string();
            let _ = self.record.write(AuditOutcome::Failed(why)).await;
        }
        gone
    }

    async fn end(
        &self,
        status: WatchStatus,
        outcome: AuditOutcome,
    ) -> Result<WatchStatus, WatchError> {
        self.watches.set(&self.watch, status.clone());
        self.record.write(outcome).await.map(|()| status)
    }

    /// Looks for the player, tells it to start the title and asks whether it
    /// does, until it plays or nothing more is to be tried. `first` hears of
    /// an end that came with the first command and is dropped when the watch
    /// goes on; later, nobody is left to tell when the end cannot be audited.
    async fn run(
        self,
        before: Vec<Player>,
        first: oneshot::Sender<Result<WatchStatus, WatchError>>,
    ) {
        let started = tokio::time::Instant::now();
        let mut first = Some(first);
        let mut commands = Vec::new();
        // Whom the first command went to: no other player gets one.
        let mut told: Option<Player> = None;
        let mut seen = None;
        let mut looked = Ok(before.clone());
        loop {
            if let Ok(now) = looked {
                let found = match &told {
                    None => self.pick(&before, &now),
                    Some(player) if holds(&now, &player.id) => Pick::One(player.clone()),
                    Some(_) => Pick::Nobody,
                };
                let target = match &found {
                    Pick::One(player) => Some(player.clone()),
                    _ => None,
                };
                // What was there before the request is no look of this watch.
                if first.is_none() {
                    seen = Some(found);
                }
                if let Some(player) = target {
                    let waiting = WatchStatus::waiting(Some(player.clone()), self.request.resume);
                    self.watches.set(&self.watch, waiting);
                    told = Some(player.clone());
                    let answer = self.command(&player).await;
                    let taken = answer.is_ok();
                    let refused =
                        matches!(&answer, Err(error) if reason_of(error) == WatchReason::Refused);
                    commands.push(answer);
                    if taken {
                        first = None;
                        match self.confirmed(&player).await {
                            None => return,
                            Some(true) => {
                                let playing = WatchStatus::playing(player, self.request.resume);
                                let _ = self.end(playing, AuditOutcome::Succeeded).await;
                                return;
                            }
                            Some(false) => {}
                        }
                    }
                    // Said at once to whoever still waits for it.
                    let at_once = refused && first.is_some();
                    if !self.request.own || at_once || commands.len() >= COMMANDS_MAX {
                        break;
                    }
                }
            }
            first = None;
            if started.elapsed() >= self.wait.deadline {
                break;
            }
            tokio::time::sleep(self.wait.interval).await;
            looked = self.players().await;
            if self.replaced().await {
                return;
            }
        }
        let (state, reason, players, why) = end_of(self.request.own, &commands, seen);
        let status = WatchStatus {
            state,
            reason: Some(reason),
            players,
            player: told.map(Playing::from),
            resume: self.request.resume,
        };
        let ended = self.end(status, AuditOutcome::Failed(why)).await;
        if let Some(first) = first {
            let _ = first.send(ended);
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
                    application: provider.application(),
                    error,
                }
            })
        });
        Ok(PlayerSources {
            sources: join_all(sources).await,
        })
    }

    /// Starts `request` on a player of `source`: at once when the one named is
    /// there, else as soon as it appears, within [`Wait::deadline`]. The
    /// answer is that the watch waits, or that it already failed; whether the
    /// title plays is read later. Only the authentication layer may supply
    /// `device`, a verified live session.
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
            .add(&who.name, own, place, source, &request)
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
        if let Pick::One(player) = attempt.pick(&before, &before) {
            answer.player = Some(player.into());
        }
        // The end is audited as the request that asked for it: the same
        // front end, reason and operation (ADR 22, ADR 23).
        let context = crate::audit::current();
        let operation = crate::actions::operation_now();
        let (first, ended) = oneshot::channel();
        tokio::spawn(async move {
            let run = async move {
                match operation {
                    Some(id) => crate::actions::within(&id, attempt.run(before, first)).await,
                    None => attempt.run(before, first).await,
                }
            };
            match context {
                Some(context) => crate::audit::within(context, run).await,
                None => run.await,
            }
        });
        if let Ok(Ok(ended)) = tokio::time::timeout(SAID_WITHIN, ended).await {
            let status = ended?;
            answer.state = status.state;
            answer.player = status.player;
            answer.reason = status.reason;
            answer.wait_secs = 0;
        }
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

    /// The newest watch this caller started for `item` of `source` on another
    /// device, while it is kept.
    #[must_use]
    pub fn media_watch_latest(
        &self,
        asker: &Asker,
        source: &str,
        item: &str,
    ) -> Option<WatchStatus> {
        self.watches.latest(&asker.principal()?.name, source, item)
    }

    /// Moves `operation`, which started the watch `id`, to its end, and says
    /// where it stands in `lang`.
    pub(crate) fn follow_watch(&self, operation: &Operation, id: String, lang: Lang) {
        let (watches, wait) = (self.watches.clone(), self.watch_wait);
        let operations: Arc<Operations> = self.operations.clone();
        let operation = operation.id.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(wait.interval).await;
                // Only a newer request takes a watch away this soon.
                let (state, detail) = watches.get(&id).map_or_else(
                    || {
                        let replaced = text_of(lang, "media.watch.replaced");
                        (OperationState::Failed, replaced.to_owned())
                    },
                    |status| (operation_state(&status), status.sentence(lang)),
                );
                operations.set(&operation, state, Some(detail), None, time::now_unix());
                if state.is_final() {
                    return;
                }
            }
        });
    }
}

/// Where the operation of a watch on another device stands. An application
/// left open for the person to choose the title in is no failure; a device
/// that is not there is one.
pub(crate) fn operation_state(status: &WatchStatus) -> OperationState {
    match (status.state, status.reason) {
        (WatchState::Waiting, _) => OperationState::Running,
        (WatchState::Playing, _) | (WatchState::Open, Some(WatchReason::Unconfirmed)) => {
            OperationState::Succeeded
        }
        (WatchState::Open | WatchState::Failed, _) => OperationState::Failed,
    }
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
