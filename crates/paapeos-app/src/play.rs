//! Playing a game on whichever gaming computer is best now (ADR 50): the
//! games of all the computers joined, the one computer to play each on, and
//! giving a computer back.
//!
//! Looking wakes nothing: a computer is woken only by [`Service::play_game`],
//! which somebody asked for. What was started through paapeOS is remembered
//! by the computer it was started on, so that whoever started it may end it
//! and goes on where they left it; what somebody starts in the streaming
//! program itself is known to nobody here. Which game is in no audit event.

use crate::games_send::acts_as_somebody;
use crate::gaming::{Admitted, GamingAnswer, Joining};
use crate::household::GAMES;
use crate::media_watch::text_of;
use crate::{section, ActionError, Service};
use paapeos_core::api::actions::{ErrorKind, Operation, OperationState};
use paapeos_core::games::{cover_path, GameQuery, Television};
use paapeos_core::gaming::{
    choose, game_key, join, Candidate, ComputerApp, ComputerEntry, ComputerState, ComputerStatus,
    ComputersView, GameComputer, GameTile, GamesToPlay, Joined, Reason,
};
use paapeos_core::model::{time, AuditOutcome, Principal};
use paapeos_core::people::Asker;
use paapeos_core::ports::StateStore;
use paapeos_core::presentation::i18n::Lang;
use paapeos_core::service::Capability;
use paapeos_core::Section;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// The audit name of playing a game.
pub const PLAY_AUDIT: &str = "gaming.play";
/// The audit name of giving a computer back.
pub const RELEASE_AUDIT: &str = "gaming.release";
/// Where what was started on a computer is kept: `gaming/started/<computer>`.
const STARTED: &str = "gaming/started/";
/// Where the computer a person played each game on last is kept:
/// `gaming/last/<person>`.
const LAST: &str = "gaming/last/";
/// How many games that is kept for.
const LAST_KEPT: usize = 200;
/// How long who started something is remembered.
const STARTED_SECS: u64 = 12 * 60 * 60;
/// How long a start on a computer that stays free is remembered: longer than
/// any wake-up and the opening of the player after it. Whoever plays there
/// later is not taken for who pressed Play and left.
const UNUSED_SECS: u64 = 30 * 60;
/// For how long the page of a game goes on from the reader's last press.
const TOLD_SECS: u64 = 600;
/// How long a computer that was ready stays free before the page speaks of
/// pairing.
const PAIRING_SECS: u64 = 60;
/// How many of the caller's last operations are looked through for one.
const LATEST_AMONG: usize = 50;
/// How long giving back may take: the game is asked to close, and waited for.
const RELEASE_WAIT: Duration = Duration::from_secs(25);
/// How often, and how many times, a computer given back is looked at.
const FREE_LOOKS: (u32, Duration) = (5, Duration::from_secs(1));
/// How long what a library said of a cover is kept.
const COVER_TTL: Duration = Duration::from_secs(60 * 60);
/// And that one did not answer, which is not waited for at every look.
const SILENT_TTL: Duration = Duration::from_secs(60);
/// How many covers are looked for at once: a library is one small server.
const COVERS_AT_ONCE: usize = 12;

/// What playing keeps between requests, shared by every view of the service.
#[derive(Default)]
pub(crate) struct Played {
    /// One change of what was started at a time.
    writes: tokio::sync::Mutex<()>,
    /// The cover each game has in a library, by its key, and until when that
    /// is taken as known.
    covers: Mutex<HashMap<String, (Instant, Option<String>)>>,
}

/// Somebody who started a game on a computer through paapeOS.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Start {
    person: String,
    game: String,
    at: u64,
}

/// What was started on a computer since it was last given back.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Session {
    /// The newest start of each person.
    starts: Vec<Start>,
    /// It was seen streaming since: once it is free again, this is over.
    busy: bool,
}

/// A computer read now, with what paapeOS remembers of it.
struct Seen {
    entry: ComputerEntry,
    apps: Vec<ComputerApp>,
    can_wake: bool,
    starts: Vec<Start>,
}

/// Which game to play, and where.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlayRequest {
    /// The game, by the id of its tile or by its name.
    pub game: String,
    /// The computer; the best one when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub computer: Option<String>,
}

/// Where a game is played, as the operation of `gaming_play` answers it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chosen {
    /// The game's id.
    pub game: String,
    /// Its name.
    pub name: String,
    /// The computer's id.
    pub computer: String,
    /// The computer's name.
    pub computer_name: String,
    /// The game's place in the computer's apps.
    pub app: usize,
    /// Why that computer.
    pub reason: Reason,
    /// The same, in the caller's language.
    pub text: String,
}

/// The page of one game.
#[derive(Debug, Clone, PartialEq)]
pub struct PlayPage {
    /// The game, with the computer the page is about in `computer`.
    pub tile: GameTile,
    /// The computer the reader named, or began to play it on.
    pub named: bool,
    /// The program to open on this device.
    pub program: String,
    /// The app to choose in it.
    pub app: String,
    /// The reader began to play it there, and it answers.
    pub ready: bool,
    /// It has been ready for a while and streams nothing: the device may not
    /// be paired.
    pub pairing: bool,
    /// A wake-up of it failed, and nothing changed since.
    pub asleep: bool,
    /// The reader may stop waiting for it.
    pub may_stop: bool,
    /// Giving it back asks first: somebody else may be playing.
    pub asks: bool,
    /// The televisions the reader may send it to.
    pub televisions: Vec<Television>,
    /// Where the reader's last sending of it stands, with its sentence.
    pub latest: Option<(OperationState, String)>,
}

/// Why something was not done: the kind, what is missing, and a sentence.
type Refusal = (ErrorKind, &'static str, String);

async fn read<T: DeserializeOwned + Default>(store: &dyn StateStore, key: &str) -> T {
    let bytes = store.get(key).await.unwrap_or_else(|error| {
        tracing::warn!(%error, "what was played could not be read");
        None
    });
    bytes
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

async fn write(store: &dyn StateStore, key: &str, value: &impl Serialize) {
    let Ok(bytes) = serde_json::to_vec(value) else {
        return;
    };
    if let Err(error) = store.put(key, bytes).await {
        tracing::warn!(%error, "what was played could not be kept");
    }
}

/// The sentence for `reason` about `computer`, in `lang`.
fn sentence(lang: Lang, reason: Reason, computer: &str) -> String {
    let key = match reason {
        Reason::Yours => "games.choice.yours",
        Reason::Free => "games.choice.free",
        Reason::Waking => "games.choice.waking",
        Reason::Off => "games.choice.off",
        Reason::Busy => "games.choice.busy",
        Reason::OtherGame => "games.choice.other_game",
        Reason::MayNotWake => "games.choice.may_not_wake",
        Reason::CannotWake => "games.choice.cannot_wake",
        _ => "games.choice.unread",
    };
    text_of(lang, key).replace("{computer}", computer)
}

/// `game` played on the computer at `place` of `seen`.
fn candidate(seen: &Seen, game: &str, who: Option<&str>, last: Option<&str>) -> Candidate {
    let mine = |start: &&Start| Some(start.person.as_str()) == who;
    let mine = seen.starts.iter().find(mine);
    Candidate {
        status: seen.entry.state.ready().map(|state| state.status),
        waking: seen.entry.waking,
        can_wake: seen.can_wake,
        may_wake: seen.entry.may_wake,
        yours: mine.is_some_and(|start| start.game == game),
        yours_other: mine.is_some_and(|start| start.game != game),
        last: last == Some(seen.entry.id.as_str()),
    }
}

/// The tile of `game`, for whom `who` names and who played it last on `last`.
fn tile(
    seen: &[Seen],
    game: &Joined,
    who: Option<&str>,
    last: Option<&str>,
    lang: Lang,
) -> GameTile {
    let candidates: Vec<Candidate> = game
        .on
        .iter()
        .map(|(computer, _)| candidate(&seen[*computer], &game.key, who, last))
        .collect();
    let computers: Vec<GameComputer> = game
        .on
        .iter()
        .zip(&candidates)
        .map(|((computer, app), candidate)| {
            let entry = &seen[*computer].entry;
            let reason = candidate.reason();
            GameComputer {
                id: entry.id.clone(),
                name: entry.name.clone(),
                app: *app,
                reason,
                text: sentence(lang, reason, &entry.name),
                may_release: entry.may_release,
            }
        })
        .collect();
    let (place, reason) = choose(&candidates).unwrap_or((0, Reason::Unread));
    let every = reason == Reason::Busy
        && computers.len() > 1
        && computers.iter().all(|one| one.reason == Reason::Busy);
    GameTile {
        id: game.key.clone(),
        name: game.name.clone(),
        cover: None,
        computer: computers
            .get(place)
            .filter(|_| reason.takes())
            .map(|one| one.id.clone()),
        reason,
        text: if every {
            text_of(lang, "games.choice.every_busy").to_string()
        } else {
            computers
                .get(place)
                .map(|one| one.text.clone())
                .unwrap_or_default()
        },
        computers,
    }
}

impl Service {
    /// What was started on the computer `id`, given what it is doing now:
    /// forgotten once it is free after streaming, free and never used, or off
    /// and not waking.
    async fn session(&self, id: &str, state: &Section<ComputerState>, waking: bool) -> Vec<Start> {
        let Some(store) = self.state_store.as_deref() else {
            return Vec::new();
        };
        let key = format!("{STARTED}{id}");
        let known: Session = read(store, &key).await;
        if known.starts.is_empty() {
            return Vec::new();
        }
        let status = state.ready().map(|state| state.status);
        let now = time::now_unix();
        let unused = |start: &Start| now.saturating_sub(start.at) >= UNUSED_SECS;
        let over = |session: &Session| match status {
            Some(ComputerStatus::Free) => session.busy || session.starts.iter().all(unused),
            Some(ComputerStatus::Off) => !waking,
            _ => false,
        };
        let begins = status == Some(ComputerStatus::Busy) && !known.busy;
        if over(&known) || begins {
            let _one = self.played.writes.lock().await;
            let mut session: Session = read(store, &key).await;
            if over(&session) {
                if let Err(error) = store.delete(&key).await {
                    tracing::warn!(%error, "what was played could not be forgotten");
                }
                return Vec::new();
            }
            if begins && !session.busy {
                session.busy = true;
                write(store, &key, &session).await;
            }
        }
        let recent = |start: &Start| now.saturating_sub(start.at) < STARTED_SECS;
        known.starts.into_iter().filter(recent).collect()
    }

    /// Remembers that `who` started `game` on `computer`.
    pub(crate) async fn started(&self, who: &Principal, game: &str, computer: &str) {
        let Some(store) = self.state_store.as_deref() else {
            return;
        };
        let person = self.person_of(who).0;
        let _one = self.played.writes.lock().await;
        let key = format!("{STARTED}{computer}");
        let mut session: Session = read(store, &key).await;
        let now = time::now_unix();
        session
            .starts
            .retain(|start| start.person != person && now.saturating_sub(start.at) < STARTED_SECS);
        session.starts.push(Start {
            person: person.clone(),
            game: game.to_string(),
            at: now,
        });
        write(store, &key, &session).await;
        let key = format!("{LAST}{person}");
        let mut last: BTreeMap<String, String> = read(store, &key).await;
        if last.len() >= LAST_KEPT && !last.contains_key(game) {
            last.pop_first();
        }
        last.insert(game.to_string(), computer.to_string());
        write(store, &key, &last).await;
    }

    /// The computer the person `who` played each game on last.
    async fn last_played(&self, who: Option<&str>) -> BTreeMap<String, String> {
        match (self.state_store.as_deref(), who) {
            (Some(store), Some(who)) => read(store, &format!("{LAST}{who}")).await,
            _ => BTreeMap::new(),
        }
    }

    /// Every computer, read now, with what `asker` may do with each.
    async fn see_computers(&self, asker: Option<&Asker>) -> Vec<Seen> {
        let who = asker
            .and_then(Asker::principal)
            .map(|who| self.person_of(who).0);
        let who = who.as_deref();
        let reads = self.providers.gaming.iter().map(|source| async move {
            let computer = &source.provider;
            let id = source.source.clone();
            let apps = computer.apps();
            let state = section(Some(computer.state()), self.limit).await;
            let waking = self.wakes.waiting(&id);
            let starts = self.session(&id, &state, waking).await;
            let busy = state
                .ready()
                .is_some_and(|state| state.status == ComputerStatus::Busy);
            let mine = |start: &Start| Some(start.person.as_str()) == who;
            let audited = self.audit_log.is_some();
            let entry = ComputerEntry {
                name: computer.name(),
                address: computer.address(),
                program: computer.program(),
                apps: apps.iter().map(|app| app.name.clone()).collect(),
                state,
                may_wake: computer.can_wake()
                    && audited
                    && asker.is_some_and(|asker| self.may_wake(asker, &id)),
                waking,
                may_release: busy
                    && computer.can_release()
                    && audited
                    && asker.is_some_and(|asker| {
                        self.plays(asker) && (starts.iter().any(mine) || self.ends_any(asker, &id))
                    }),
                yours: busy && !starts.is_empty() && starts.iter().all(mine),
                id,
            };
            Seen {
                entry,
                apps,
                can_wake: computer.can_wake(),
                starts,
            }
        });
        futures::future::join_all(reads).await
    }

    pub(crate) async fn read_computers(&self, asker: Option<&Asker>) -> ComputersView {
        let seen = self.see_computers(asker).await;
        ComputersView {
            computers: seen.into_iter().map(|one| one.entry).collect(),
        }
    }

    /// Whether `asker` may play: whoever the games are shown to, but not a
    /// program let in to read.
    fn plays(&self, asker: &Asker) -> bool {
        asker
            .principal()
            .is_some_and(|actor| actor.role.for_people())
            && acts_as_somebody(asker)
            && self.household_shows(asker, GAMES)
    }

    /// Whether `asker` may end what the computer `id` streams, whoever
    /// started it.
    fn ends_any(&self, asker: &Asker, id: &str) -> bool {
        asker.principal().is_some_and(|actor| actor.role.may_act())
            && self.operates(id, Capability::GamingComputers)
    }

    /// The games of the gaming computers for `asker`, each with the computer
    /// it would be played on now and why, in `lang`; `None` when the games
    /// are not shown to them, and nothing is read then.
    pub async fn games_to_play_for(&self, asker: &Asker, lang: Lang) -> Option<GamesToPlay> {
        if !self.household_shows(asker, GAMES) {
            return None;
        }
        Some(self.games_and_computers(asker, lang).await.0)
    }

    /// The games to play and the computers they are on, from one reading.
    pub(crate) async fn games_and_computers(
        &self,
        asker: &Asker,
        lang: Lang,
    ) -> (GamesToPlay, ComputersView) {
        let seen = self.see_computers(Some(asker)).await;
        let who = asker.principal().map(|who| self.person_of(who).0);
        let last = self.last_played(who.as_deref()).await;
        let apps: Vec<_> = seen.iter().map(|one| one.apps.clone()).collect();
        let mut games: Vec<GameTile> = join(&apps)
            .iter()
            .map(|game| {
                let last = last.get(&game.key).map(String::as_str);
                tile(&seen, game, who.as_deref(), last, lang)
            })
            .collect();
        self.find_covers(&mut games).await;
        let computers = seen.into_iter().map(|one| one.entry).collect();
        (GamesToPlay { games }, ComputersView { computers })
    }

    /// The games to play and the computers, for the screens of `asker`;
    /// `None` when the games are not shown to them.
    pub async fn games_and_computers_for(
        &self,
        asker: &Asker,
        lang: Lang,
    ) -> Option<(GamesToPlay, ComputersView)> {
        if !self.household_shows(asker, GAMES) {
            return None;
        }
        Some(self.games_and_computers(asker, lang).await)
    }

    /// The cover of a game of the same name in a library of the house: a
    /// streaming service gives none without its administrator's password.
    async fn find_covers(&self, games: &mut [GameTile]) {
        // Of every library: what is found is kept for all readers, and each is
        // given only what is of a library they are shown.
        let libraries = &self.whole().providers.games;
        if self.providers.games.is_empty() {
            return;
        }
        let kept = |key: &str| {
            let covers = &self.played.covers;
            let covers = covers.lock().unwrap_or_else(PoisonError::into_inner);
            covers
                .get(key)
                .filter(|(until, _)| Instant::now() < *until)
                .map(|(_, cover)| cover.clone())
        };
        let unknown: Vec<(String, String)> = games
            .iter()
            .filter(|game| kept(&game.id).is_none())
            .take(COVERS_AT_ONCE)
            .map(|game| (game.id.clone(), game.name.clone()))
            .collect();
        let asked = unknown.into_iter().map(|(key, name)| async move {
            let query = GameQuery {
                search: Some(name),
                limit: Some(10),
                ..GameQuery::default()
            };
            let query = query.bounded().ok()?;
            let mut answered = true;
            for library in libraries {
                let page = section(Some(library.browse(&query)), self.limit).await;
                answered &= page.ready().is_some();
                let found = page
                    .ready()
                    .into_iter()
                    .flat_map(|page| &page.games)
                    .find(|game| game.has_cover && game_key(&game.name) == key);
                if let Some(game) = found {
                    let path = cover_path(&library.source, game.id);
                    return Some((key, Some(path), COVER_TTL));
                }
            }
            Some((key, None, if answered { COVER_TTL } else { SILENT_TTL }))
        });
        for (key, cover, known) in futures::future::join_all(asked).await.into_iter().flatten() {
            let mut covers = self
                .played
                .covers
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let now = Instant::now();
            covers.retain(|_, (until, _)| now < *until);
            covers.insert(key, (now + known, cover));
        }
        for game in games {
            // Another library may be shown to another reader.
            game.cover = kept(&game.id).flatten().filter(|cover| {
                let of = |source: &str| cover.starts_with(&format!("/api/v1/games/{source}/"));
                self.providers.games.iter().any(|one| of(&one.source))
            });
        }
    }

    /// The game `game` as `asker` would play it now, on `computer` when they
    /// name one.
    async fn game_tile(
        &self,
        seen: &[Seen],
        who: Option<&Principal>,
        game: &str,
        computer: Option<&str>,
        lang: Lang,
    ) -> Result<GameTile, Refusal> {
        let who = who.map(|who| self.person_of(who).0);
        let last = self.last_played(who.as_deref()).await;
        let key = game_key(game);
        let apps: Vec<_> = seen.iter().map(|one| one.apps.clone()).collect();
        let mut found = join(&apps)
            .into_iter()
            .find(|one| one.key == key)
            .ok_or_else(|| {
                let why = text_of(lang, "games.choice.no_game").to_string();
                (ErrorKind::NotFound, "game", why)
            })?;
        if let Some(named) = computer {
            found.on.retain(|(place, _)| seen[*place].entry.id == named);
            if found.on.is_empty() {
                let why = text_of(lang, "games.choice.not_there").to_string();
                return Err((ErrorKind::NotFound, "computer", why));
            }
        }
        let last = last.get(&key).map(String::as_str);
        Ok(tile(seen, &found, who.as_deref(), last, lang))
    }

    /// Where the game of `tile` is played, or why it cannot be now.
    fn chosen(tile: &GameTile) -> Result<Chosen, Refusal> {
        let computer = tile
            .computer
            .as_ref()
            .and_then(|id| tile.computers.iter().find(|one| one.id == *id));
        match computer {
            Some(computer) => Ok(Chosen {
                game: tile.id.clone(),
                name: tile.name.clone(),
                computer: computer.id.clone(),
                computer_name: computer.name.clone(),
                app: computer.app,
                reason: computer.reason,
                text: computer.text.clone(),
            }),
            None => {
                let (kind, needs) = match tile.reason {
                    Reason::MayNotWake => (ErrorKind::Forbidden, "role operator"),
                    Reason::CannotWake => (ErrorKind::NotConfigured, "options.mac"),
                    Reason::Unread => (ErrorKind::Failed, "computer"),
                    _ => (ErrorKind::Conflict, "computer"),
                };
                Err((kind, needs, tile.text.clone()))
            }
        }
    }

    /// Where the television signed in as `who` would play `game` now, told to
    /// `asker`, who may be somebody else.
    pub(crate) async fn chosen_for(
        &self,
        asker: &Asker,
        who: &Principal,
        game: &str,
        computer: Option<&str>,
        lang: Lang,
    ) -> Result<Chosen, Refusal> {
        let mut seen = self.see_computers(None).await;
        let person = self.person_of(who).0;
        let themselves = asker
            .principal()
            .is_some_and(|asker| self.person_of(asker).0 == person);
        let key = game_key(game);
        for one in &mut seen {
            // That another game there is theirs is told to nobody else.
            one.starts
                .retain(|start| themselves || start.person != person || start.game == key);
            one.entry.may_wake = one.can_wake
                && self.audit_log.is_some()
                && self.person_operates(who, &one.entry.id, Capability::GamingComputers);
        }
        let tile = self
            .game_tile(&seen, Some(who), game, computer, lang)
            .await?;
        Self::chosen(&tile)
    }

    /// Chooses the computer for a game, wakes it when it sleeps, and
    /// remembers who started what there. Opening the player is the device's
    /// own work. The answer is where; its state is running while the
    /// computer is waited for, by the operation of the call.
    ///
    /// # Errors
    ///
    /// As [`Service::gaming_wake`].
    pub async fn play_game(
        &self,
        asker: &Asker,
        request: &PlayRequest,
        lang: Lang,
    ) -> Result<(GamingAnswer, Option<(Chosen, OperationState)>), ActionError> {
        let named = request.computer.as_deref();
        let mut admitted: Admitted = self
            .admit_gaming(asker, PLAY_AUDIT, named.unwrap_or("any"))
            .await?;
        let chosen = if self.plays(asker) {
            let seen = self.see_computers(Some(asker)).await;
            let who = asker.principal();
            self.game_tile(&seen, who, &request.game, named, lang)
                .await
                .and_then(|tile| Self::chosen(&tile))
        } else {
            let why = "the games are not shown to you, or your credential only reads".to_string();
            Err((ErrorKind::Forbidden, "", why))
        };
        let chosen = match chosen {
            Ok(chosen) => chosen,
            Err((kind, needs, why)) => {
                let refused = self.refuse_gaming(&admitted, kind, needs, why).await?;
                return Ok((refused, None));
            }
        };
        admitted.target.clone_from(&chosen.computer);
        let mut state = OperationState::Succeeded;
        if chosen.reason == Reason::Off {
            let wake = admitted.to(crate::gaming::WAKE_AUDIT);
            let woken = self.wake_now(&wake, asker, &chosen.computer).await?;
            // Somebody else's wake-up began meanwhile: it is waited for too.
            let taken = matches!(woken.refusal, Some((ErrorKind::Conflict, _)));
            if !taken && woken.event.outcome != AuditOutcome::Succeeded {
                return Ok((woken, None));
            }
            // Its wait may be over by now, and then nothing would end this
            // operation.
            if !taken {
                state = OperationState::Running;
            }
        }
        if matches!(chosen.reason, Reason::Off | Reason::Waking) {
            state = match self.wakes.join(&chosen.computer) {
                Joining::Waits => OperationState::Running,
                Joining::Over if state == OperationState::Running => state,
                Joining::Over => OperationState::Succeeded,
            };
        }
        self.started(&admitted.actor, &chosen.game, &chosen.computer)
            .await;
        let done = self
            .record_gaming(
                &admitted,
                AuditOutcome::Succeeded,
                "the computer was chosen but that could not be recorded",
            )
            .await?;
        self.ran(&done).await;
        let answer = GamingAnswer {
            event: done,
            refusal: None,
        };
        Ok((answer, Some((chosen, state))))
    }

    /// Ends what the computer `id` streams, so that it is free for the next
    /// and may sleep by its own settings: for who started it through
    /// paapeOS, and for an operator. Unless nobody but the caller started
    /// it, `confirm` says that they know what is lost.
    ///
    /// The second value says how it ended, in `lang`.
    ///
    /// # Errors
    ///
    /// As [`Service::gaming_wake`].
    pub async fn release_computer(
        &self,
        asker: &Asker,
        id: &str,
        confirm: bool,
        lang: Lang,
    ) -> Result<(GamingAnswer, String), ActionError> {
        let admitted = self.admit_gaming(asker, RELEASE_AUDIT, id).await?;
        let refused = |kind, needs, why: &str| (kind, needs, why.to_string());
        let shown = self.household_shows(asker, GAMES);
        let computer = self.computer(id).filter(|_| shown);
        let seen = match computer {
            Some(_) => self.see_computers(Some(asker)).await,
            None => Vec::new(),
        };
        let entry = seen.iter().map(|one| &one.entry).find(|one| one.id == id);
        let (Some(computer), Some(entry)) = (computer, entry) else {
            let why = "there is no such gaming computer";
            return self
                .refused_release(&admitted, refused(ErrorKind::NotFound, "computer", why))
                .await;
        };
        let busy = entry
            .state
            .ready()
            .is_some_and(|state| state.status == ComputerStatus::Busy);
        let name = computer.provider.name();
        let refusal = if !computer.provider.can_release() {
            let why = "no name and password of its streaming service are configured";
            Some(refused(ErrorKind::NotConfigured, "options.username", why))
        } else if !busy {
            let why = text_of(lang, "games.release.not_busy").replace("{computer}", &name);
            Some((ErrorKind::State, "computer", why))
        } else if !entry.may_release {
            let why = text_of(lang, "games.release.not_yours").replace("{computer}", &name);
            Some((ErrorKind::Forbidden, "role operator", why))
        } else if !entry.yours && !confirm {
            let why = text_of(lang, "games.release.ask_first").replace("{computer}", &name);
            Some((ErrorKind::Invalid, "confirm", why))
        } else {
            None
        };
        if let Some(refusal) = refusal {
            return self.refused_release(&admitted, refusal).await;
        }
        self.record_gaming(
            &admitted,
            AuditOutcome::Requested,
            "the request could not be recorded, so nothing was ended",
        )
        .await?;
        let provider = computer.provider.clone();
        let mut outcome = match tokio::time::timeout(RELEASE_WAIT, provider.release()).await {
            Ok(Ok(())) => AuditOutcome::Succeeded,
            Ok(Err(error)) => AuditOutcome::Failed(error.to_string()),
            Err(_) => AuditOutcome::Failed("timed out".to_string()),
        };
        if outcome == AuditOutcome::Succeeded && !self.is_free_soon(id).await {
            outcome = AuditOutcome::Failed("it was told to end it, and still streams".to_string());
        }
        let done = self
            .record_gaming(
                &admitted,
                outcome,
                "it was told to end it but the result could not be recorded",
            )
            .await?;
        self.ran(&done).await;
        let said = match &done.outcome {
            AuditOutcome::Failed(reason) => {
                text_of(lang, "games.release.failed").replace("{reason}", reason)
            }
            _ => text_of(lang, "games.release.done").to_string(),
        };
        let said = said.replace("{computer}", &name);
        let answer = GamingAnswer {
            event: done,
            refusal: None,
        };
        Ok((answer, said))
    }

    async fn refused_release(
        &self,
        admitted: &Admitted,
        (kind, needs, why): Refusal,
    ) -> Result<(GamingAnswer, String), ActionError> {
        let answer = self.refuse_gaming(admitted, kind, needs, why).await?;
        Ok((answer, String::new()))
    }

    /// Whether the computer `id` stops streaming within a few looks; what was
    /// started there is forgotten then.
    async fn is_free_soon(&self, id: &str) -> bool {
        let Some(computer) = self.computer(id) else {
            return false;
        };
        for look in 0..FREE_LOOKS.0 {
            if look > 0 {
                tokio::time::sleep(FREE_LOOKS.1).await;
            }
            let state = section(Some(computer.provider.state()), self.limit).await;
            let status = state.ready().map(|state| state.status);
            if matches!(status, Some(ComputerStatus::Free | ComputerStatus::Off)) {
                self.session(id, &state, false).await;
                return true;
            }
        }
        false
    }

    /// The caller's newest operation of `action` that `is` about something,
    /// while it is still told.
    pub(crate) fn told_lately(
        &self,
        asker: &Asker,
        action: &str,
        is: impl Fn(&serde_json::Value) -> bool,
    ) -> Option<Operation> {
        let now = time::now_unix();
        self.operations_of(asker.principal()?, LATEST_AMONG)
            .into_iter()
            .filter(|one| one.action == action)
            .filter(|one| now.saturating_sub(one.updated_unix) < TOLD_SECS)
            .find(|one| one.result.as_ref().is_some_and(&is))
    }

    /// The page of the game `game` for `asker`: on the computer they name,
    /// else on the one they began to play it on, else on the best.
    ///
    /// # Errors
    ///
    /// The kind of refusal and a sentence.
    pub async fn play_page(
        &self,
        asker: &Asker,
        game: &str,
        computer: Option<&str>,
        lang: Lang,
    ) -> Result<PlayPage, (ErrorKind, String)> {
        let short = |(kind, _, why): Refusal| (kind, why);
        if !self.household_shows(asker, GAMES) {
            let why = text_of(lang, "games.not_shown").to_string();
            return Err((ErrorKind::NotFound, why));
        }
        let key = game_key(game);
        let begun = self.told_lately(asker, crate::actions::catalog::GAMING_PLAY, |result| {
            result["game"] == key.as_str()
                && computer.is_none_or(|computer| result["computer"] == computer)
        });
        let begun_on = begun
            .as_ref()
            .filter(|one| one.state != OperationState::Failed)
            .and_then(|one| one.result.as_ref()?["computer"].as_str());
        let seen = self.see_computers(Some(asker)).await;
        let who = asker.principal();
        let mut all = self
            .game_tile(&seen, who, game, None, lang)
            .await
            .map_err(short)?;
        let named = computer.or(begun_on);
        if let Some(named) = named {
            let one = self
                .game_tile(&seen, who, game, Some(named), lang)
                .await
                .map_err(short)?;
            // What they began on is left once it can no longer be played there.
            if computer.is_some() || one.reason.takes() {
                all = GameTile {
                    computers: all.computers,
                    ..one
                };
            }
        }
        // The computer the page is about, also when it cannot be taken.
        let about = all
            .computer
            .clone()
            .or_else(|| computer.map(str::to_string))
            .or_else(|| {
                let same = |one: &&GameComputer| one.reason == all.reason;
                all.computers.iter().find(same).map(|one| one.id.clone())
            });
        let one = seen
            .iter()
            .find(|one| Some(&one.entry.id) == about.as_ref());
        let app = all
            .computers
            .iter()
            .find(|one| Some(&one.id) == about.as_ref())
            .and_then(|on| one?.apps.get(on.app))
            .map(|app| app.name.clone())
            .unwrap_or_default();
        let begun = begun.filter(|begun| {
            let on = begun.result.as_ref().map(|result| &result["computer"]);
            on.and_then(serde_json::Value::as_str) == about.as_deref()
        });
        let state = begun.as_ref().map(|one| one.state);
        // Given back since, it is started anew.
        let person = who.map(|who| self.person_of(who).0);
        let started = one.is_some_and(|one| {
            let mine = |start: &Start| Some(&start.person) == person.as_ref() && start.game == key;
            one.starts.iter().any(mine)
        });
        let ready = all.reason == Reason::Yours
            || (all.reason == Reason::Free
                && state == Some(OperationState::Succeeded)
                && (started || self.state_store.is_none()));
        let now = time::now_unix();
        let waited = begun
            .as_ref()
            .is_some_and(|one| now.saturating_sub(one.updated_unix) >= PAIRING_SECS);
        let sent = self.told_lately(asker, crate::actions::catalog::GAMES_SEND, |result| {
            result["play"].as_str().map(game_key) == Some(key.clone())
        });
        Ok(PlayPage {
            named: computer.is_some(),
            program: one.map(|one| one.entry.program.clone()).unwrap_or_default(),
            app,
            ready,
            pairing: ready && waited && all.reason == Reason::Free,
            asleep: state == Some(OperationState::Failed) && all.reason == Reason::Off,
            may_stop: one.is_some_and(|one| one.entry.waking && one.entry.may_wake),
            asks: one.is_some_and(|one| !one.entry.yours),
            televisions: self.televisions_for(asker, None).await.televisions,
            latest: sent.and_then(|one| Some((one.state, one.detail?))),
            tile: GameTile {
                computer: about,
                ..all
            },
        })
    }
}

#[cfg(test)]
mod tests;
