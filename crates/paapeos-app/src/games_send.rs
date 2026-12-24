//! A game sent to a television (ADR 50): kept for that one device until
//! somebody there answers, sixty seconds pass or another is sent after it.
//!
//! The server never calls a television, which has no address it could be
//! reached at: the application on it asks what waits for it while nothing
//! plays there, and puts one question on the screen. Nothing opens by itself.
//! Whoever sent it follows the operation of `games_send`, whose sentence says
//! where it is.

use crate::actions::operations::Operations;
use crate::gaming::{event, Admitted, GamingAnswer};
use crate::household::GAMES;
use crate::media_watch::text_of;
use crate::{ActionError, Service};
use paapeos_core::access::{Level, Resource, Subject};
use paapeos_core::api::actions::{ErrorKind, OperationId, OperationState};
use paapeos_core::credentials::{holder, ActorKind};
use paapeos_core::games::{
    SentAnswer, SentGame, SentView, SentWhat, Television, TelevisionsView, SENT_SECONDS,
};
use paapeos_core::gaming::game_key;
use paapeos_core::model::{time, AuditOutcome, Role};
use paapeos_core::people::Asker;
use paapeos_core::ports::{AuditLog, ProviderError};
use paapeos_core::presentation::i18n::Lang;
use paapeos_core::session::SessionRecord;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::time::Instant;

/// The audit name of sending a game to a television.
pub const SEND_AUDIT: &str = "games.send";
/// The audit name of how it ended.
pub const SENT_AUDIT: &str = "games.sent";
/// How long a television that said yes is given to open the game, besides
/// the wake-up of a computer.
const OPENS_WITHIN: Duration = Duration::from_secs(120);

/// What to send, and where.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SendRequest {
    /// The service id of the library or the gaming computer; empty for a
    /// game of the gaming computers on the best of them.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source: String,
    /// The game's id in the library.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub game: Option<u64>,
    /// The application's place in the computer's declared list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<usize>,
    /// A game of the gaming computers, by the id of its tile or its name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub play: Option<String>,
    /// The television, by the id the list of them gives.
    pub television: String,
}

/// One thing to play, and where it may be sent.
#[derive(Debug, Clone, PartialEq)]
pub struct SendPage {
    /// The thing.
    pub what: SentWhat,
    /// The service id of its library or computer.
    pub source: String,
    /// The game's id in the library.
    pub game: Option<u64>,
    /// The application's place in the computer's list.
    pub app: Option<usize>,
    /// The televisions the reader may send it to.
    pub televisions: Vec<Television>,
    /// Where the reader's last sending of it stands, with its sentence.
    pub latest: Option<(OperationState, String)>,
}

/// The games waiting for an answer, by the session of their television: one
/// at a time each. Shared by every view of the service.
#[derive(Default)]
pub(crate) struct Sends(Mutex<HashMap<String, Sending>>);

/// One game waiting for an answer, or being opened after a yes.
#[derive(Clone)]
struct Sending {
    game: SentGame,
    /// The library or the computer it is of.
    source: String,
    /// The game of the gaming computers it is, when one was sent.
    play: Option<String>,
    actor: String,
    /// What it is about, as the audit log names it.
    target: String,
    /// The television's name.
    television: String,
    lang: Lang,
    /// Somebody said yes, and it is being opened.
    accepted: bool,
    until: Instant,
    opens_within: Duration,
}

impl Sending {
    /// The sentence `key` about it, in its sender's language.
    fn said(&self, key: &'static str) -> String {
        let game = match &self.game.what {
            SentWhat::Computer { name, app, .. } => app.as_ref().unwrap_or(name),
            SentWhat::Title { name, .. } => name,
            _ => &self.source,
        };
        text_of(self.lang, key)
            .replace("{television}", &self.television)
            .replace("{game}", game)
    }
}

impl Sends {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, Sending>> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Takes the game `id` off the television `session`, if it still holds
    /// it, said yes to or not as `accepted` asks: whoever takes it ends it,
    /// so it ends once.
    fn take(&self, session: &str, id: &str, accepted: bool) -> Option<Sending> {
        let mut sends = self.lock();
        let held = sends.get(session)?;
        if held.game.id != id || held.accepted != accepted {
            return None;
        }
        sends.remove(session)
    }

    /// Takes it once its time is over; else until when it has.
    fn take_late(&self, session: &str, id: &str) -> Option<Result<Sending, Instant>> {
        let mut sends = self.lock();
        let held = sends.get(session).filter(|held| held.game.id == id)?;
        if held.until > Instant::now() {
            return Some(Err(held.until));
        }
        sends.remove(session).map(Ok)
    }
}

/// How a game sent ends, for its sender and for the audit log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    Opened,
    NotOpened,
    NotNow,
    NoAnswer,
    Replaced,
    NotShown,
    Unknown,
}

impl End {
    fn key(self) -> &'static str {
        match self {
            End::Opened => "games.send.opened",
            End::NotOpened => "games.send.not_opened",
            End::NotNow => "games.send.not_now",
            End::NoAnswer => "games.send.no_answer",
            End::Replaced => "games.send.replaced",
            End::NotShown => "games.send.not_shown",
            End::Unknown => "games.send.unknown",
        }
    }

    fn state(self) -> OperationState {
        match self {
            End::Opened => OperationState::Succeeded,
            End::Unknown => OperationState::Uncertain,
            _ => OperationState::Failed,
        }
    }

    fn outcome(self) -> AuditOutcome {
        let why = match self {
            End::Opened => return AuditOutcome::Succeeded,
            End::NotOpened => "it did not open there",
            End::NotNow => "not now, somebody there said",
            End::NoAnswer => "nobody there answered in time",
            End::Replaced => "another game was sent there after it",
            End::NotShown => "the account signed in there is not shown it",
            End::Unknown => "the television did not say whether it opened",
        };
        AuditOutcome::Failed(why.to_string())
    }
}

/// Ends `sending`, said by `actor`: the audit log, then the operation.
async fn finish(
    operations: &Operations,
    audit: &Arc<dyn AuditLog>,
    sending: &Sending,
    end: End,
    actor: &str,
) {
    let mut ended = event(actor, SENT_AUDIT, &sending.target, end.outcome());
    ended.operation = Some(sending.game.id.clone());
    let mut detail = sending.said(end.key());
    if let Err(error) = audit.record(ended).await {
        detail = format!("{detail} (this end could not be audited: {error})");
    }
    if let Some(id) = OperationId::parse(&sending.game.id) {
        operations.set(&id, end.state(), Some(detail), None, time::now_unix());
    }
}

/// Why a game was not sent: the kind, what is missing, and a sentence.
pub(crate) type Refusal = (ErrorKind, &'static str, String);

/// Whether `asker` is a person, or a device of theirs, or a program that is
/// let in to do more than read. A device approved by a person (`ana/phone`)
/// is them, whatever its role; an issued credential (`bot`) is no device of
/// anybody's.
pub(crate) fn acts_as_somebody(asker: &Asker) -> bool {
    asker.principal().is_some_and(|actor| {
        let theirs = asker.kind == Some(ActorKind::Client) && holder(&actor.name) != actor.name;
        theirs || asker.is_person() || actor.role != Role::Viewer
    })
}

impl Service {
    /// Whether `asker` may send something to `television`: whoever it is
    /// signed in as, in person or from a device of theirs; else as a rule of
    /// `[access]` about it says, and without one an operator. Any other
    /// program let in to read sends nothing.
    fn may_send_to(&self, asker: &Asker, television: &SessionRecord) -> bool {
        let Some(actor) = asker
            .principal()
            .filter(|actor| actor.role.for_people() && self.household_shows(asker, GAMES))
        else {
            return false;
        };
        if holder(&actor.name) == holder(&television.principal.name) {
            return acts_as_somebody(asker);
        }
        let resource = Resource::Television(&television.device);
        if self.access.rule(&resource).is_none() {
            return actor.role.may_act();
        }
        asker.is_person()
            && self
                .access
                .allows(&Subject::person(actor), &resource, None, Level::Operate)
    }

    /// The televisions `asker` may send a game to, the one used last first.
    /// `from` is the session that asks: a television is offered none.
    pub async fn televisions_for(&self, asker: &Asker, from: Option<&str>) -> TelevisionsView {
        let Some(people) = &self.people else {
            return TelevisionsView::default();
        };
        let mut all = people.televisions().await.unwrap_or_else(|error| {
            tracing::warn!(%error, "the televisions could not be read");
            Vec::new()
        });
        if from.is_some_and(|from| all.iter().any(|one| one.id == from)) {
            return TelevisionsView::default();
        }
        all.retain(|television| self.may_send_to(asker, television));
        TelevisionsView {
            televisions: all
                .into_iter()
                .map(|record| Television {
                    id: record.id,
                    name: record.device,
                    last_used_at: time::rfc3339(record.last_used_at),
                })
                .collect(),
        }
    }

    /// Whether there is a television `asker` may send a game to.
    pub async fn sends_games(&self, asker: &Asker, from: Option<&str>) -> bool {
        !self
            .televisions_for(asker, from)
            .await
            .televisions
            .is_empty()
    }

    /// What the page of one thing to play shows `asker`, or why there is
    /// none.
    ///
    /// # Errors
    ///
    /// The kind of refusal and a sentence.
    pub async fn game_send_page(
        &self,
        asker: &Asker,
        source: &str,
        game: Option<u64>,
        app: Option<usize>,
    ) -> Result<SendPage, (ErrorKind, String)> {
        let what = self
            .sendable(asker, source, game, app)
            .await
            .map_err(|(kind, _, why)| (kind, why))?;
        let televisions = self.televisions_for(asker, None).await.televisions;
        let same = |sent: &serde_json::Value| {
            matches!(serde_json::from_value(sent.clone()), Ok(SendRequest { source: of, game: g, app: a, play: None, .. })
                if of == source && g == game && a == app)
        };
        let latest = self
            .told_lately(asker, crate::actions::catalog::GAMES_SEND, same)
            .and_then(|one| Some((one.state, one.detail?)));
        Ok(SendPage {
            what,
            source: source.to_string(),
            game,
            app,
            televisions,
            latest,
        })
    }

    /// What `request` names, read where it is: its name and its address are
    /// never taken from whoever sends it.
    pub(crate) async fn sendable(
        &self,
        asker: &Asker,
        source: &str,
        game: Option<u64>,
        app: Option<usize>,
    ) -> Result<SentWhat, Refusal> {
        if !self.household_shows(asker, GAMES) {
            let why = "the games are not shown to you".to_string();
            return Err((ErrorKind::NotFound, "source", why));
        }
        if let Some(computer) = self.computer(source) {
            if game.is_some() {
                let why = "a computer takes app, not game".to_string();
                return Err((ErrorKind::Invalid, "app", why));
            }
            let app = match app {
                Some(place) => {
                    let declared = computer.provider.apps().into_iter().nth(place);
                    let none = || {
                        let why = format!("{source} has no such application declared");
                        (ErrorKind::NotFound, "app", why)
                    };
                    Some(declared.ok_or_else(none)?.name)
                }
                None => None,
            };
            return Ok(SentWhat::Computer {
                id: source.to_string(),
                name: computer.provider.name(),
                app,
            });
        }
        let Some(game) = game.filter(|_| app.is_none()) else {
            let why = "there is no such gaming computer, and a library takes game".to_string();
            return Err((ErrorKind::NotFound, "source", why));
        };
        match self.library_game(source, game).await {
            Ok(game) => Ok(SentWhat::Title {
                name: game.name,
                address: game.url,
            }),
            Err(error) => {
                let kind = match error {
                    ProviderError::NotFound(_) => ErrorKind::NotFound,
                    _ => ErrorKind::Failed,
                };
                Err((kind, "game", error.to_string()))
            }
        }
    }

    /// The television to send to, the library or the computer to play from,
    /// and what to play there, or why not.
    async fn to_send(
        &self,
        asker: &Asker,
        request: &SendRequest,
        lang: Lang,
    ) -> Result<(SessionRecord, String, SentWhat), Refusal> {
        let gone = || {
            let why = "no such television is signed in".to_string();
            (ErrorKind::NotFound, "television", why)
        };
        let people = self.people.as_ref().ok_or_else(gone)?;
        let televisions = people
            .televisions()
            .await
            .map_err(|error| (ErrorKind::Failed, "television", error))?;
        let television = televisions
            .into_iter()
            .find(|one| one.id == request.television)
            .ok_or_else(gone)?;
        if !self.may_send_to(asker, &television) {
            let why = "only who is signed in on that television, an operator, or a person [access] lets operate it, may send a game to it";
            return Err((ErrorKind::Forbidden, "television", why.to_string()));
        }
        let (source, app) = match &request.play {
            None => (request.source.clone(), request.app),
            Some(_) if request.game.is_some() || request.app.is_some() => {
                let why = "play takes neither game nor app".to_string();
                return Err((ErrorKind::Invalid, "play", why));
            }
            // Whoever is signed in there wakes the computer, or may not.
            Some(play) => {
                let named = Some(request.source.as_str()).filter(|source| !source.is_empty());
                let who = &television.principal;
                let chosen = self.chosen_for(asker, who, play, named, lang).await;
                let chosen = chosen.map_err(|(kind, needs, why)| match kind {
                    ErrorKind::Forbidden => {
                        let why = text_of(lang, "games.send.may_not_wake")
                            .replace("{television}", &television.device);
                        (kind, needs, why)
                    }
                    _ => (kind, needs, why),
                })?;
                (chosen.computer, Some(chosen.app))
            }
        };
        let what = self.sendable(asker, &source, request.game, app).await?;
        Ok((television, source, what))
    }

    /// Sends a game to a television for `asker` and begins waiting for an
    /// answer. A refusal is not an error: it comes back as an event whose
    /// outcome is [`AuditOutcome::Refused`]. The operation of the call is
    /// what the sender follows, in `lang`; its id is what the television
    /// answers.
    ///
    /// # Errors
    ///
    /// As [`Service::gaming_wake`].
    pub async fn games_send(
        &self,
        asker: &Asker,
        request: &SendRequest,
        lang: Lang,
    ) -> Result<(GamingAnswer, String), ActionError> {
        let about = match request.source.as_str() {
            "" => "any",
            source => source,
        };
        let mut admitted: Admitted = self.admit_gaming(asker, SEND_AUDIT, about).await?;
        let (television, source, what) = match self.to_send(asker, request, lang).await {
            Ok(found) => found,
            Err((kind, needs, why)) => {
                let refused = self.refuse_gaming(&admitted, kind, needs, why).await?;
                return Ok((refused, String::new()));
            }
        };
        admitted.target = format!("{source} on {}", television.device);
        let Some(id) = crate::actions::operation_now() else {
            let why = "a game is sent by the action games_send alone".to_string();
            let refused = self
                .refuse_gaming(&admitted, ErrorKind::Invalid, "", why)
                .await?;
            return Ok((refused, String::new()));
        };
        let play = request.play.as_deref().map(game_key);
        let wakes = self
            .computer(&source)
            .map_or(Duration::ZERO, |one| one.provider.wake_wait());
        let sending = Sending {
            game: SentGame {
                id: id.clone(),
                from: self
                    .people
                    .as_ref()
                    .map(|people| people.shown_name(&admitted.actor.name))
                    .unwrap_or_default(),
                what,
            },
            source,
            play,
            actor: admitted.actor.name.clone(),
            target: admitted.target.clone(),
            television: television.device.clone(),
            lang,
            accepted: false,
            until: Instant::now() + Duration::from_secs(SENT_SECONDS),
            opens_within: OPENS_WITHIN + wakes,
        };
        self.record_gaming(
            &admitted,
            AuditOutcome::Requested,
            "the request could not be recorded, so nothing was sent",
        )
        .await?;
        let waiting = sending.said("games.send.waiting");
        let session = television.id.clone();
        let before = self.sends.lock().insert(session.clone(), sending);
        if let Some(before) = before {
            let actor = admitted.actor.name.as_str();
            // After a yes it is being opened there, and may well open.
            let end = if before.accepted {
                End::Unknown
            } else {
                End::Replaced
            };
            finish(&self.operations, &admitted.audit, &before, end, actor).await;
        }
        self.end_in_time(session, id, admitted.audit.clone());
        let done = self
            .record_gaming(
                &admitted,
                AuditOutcome::Succeeded,
                "the game was sent but that could not be recorded",
            )
            .await?;
        self.ran(&done).await;
        let answer = GamingAnswer {
            event: done,
            refusal: None,
        };
        Ok((answer, waiting))
    }

    /// Ends the game `id` when nobody answers it in time, or when the
    /// television that said yes never says whether it opened.
    fn end_in_time(&self, session: String, id: String, audit: Arc<dyn AuditLog>) {
        let (sends, operations) = (self.sends.clone(), self.operations.clone());
        let waiting = async move {
            loop {
                match sends.take_late(&session, &id) {
                    None => return,
                    Some(Err(until)) => tokio::time::sleep_until(until).await,
                    Some(Ok(late)) => {
                        let end = if late.accepted {
                            End::Unknown
                        } else {
                            End::NoAnswer
                        };
                        finish(&operations, &audit, &late, end, &late.actor).await;
                        return;
                    }
                }
            }
        };
        // The end is audited as the request that asked for it (ADR 22).
        let context = crate::audit::current();
        tokio::spawn(async move {
            match context {
                Some(context) => crate::audit::within(context, waiting).await,
                None => waiting.await,
            }
        });
    }

    /// What waits for an answer on the television that asks with its own
    /// session, which is known for a television from then on; `None` when the
    /// games are not shown to the account signed in there.
    ///
    /// # Errors
    ///
    /// A sentence, when it could not be written that it is a television.
    pub async fn sent_to(&self, asker: &Asker, session: &str) -> Result<Option<SentView>, String> {
        if let Some(people) = &self.people {
            people.mark_television(session).await?;
        }
        if !self.household_shows(asker, GAMES) {
            return Ok(None);
        }
        let held = self
            .sends
            .lock()
            .get(session)
            .filter(|held| !held.accepted && held.until > Instant::now())
            .cloned();
        let Some(held) = held else {
            return Ok(Some(SentView::default()));
        };
        let shown = self.computer(&held.source).is_some()
            || self
                .providers
                .games
                .iter()
                .any(|one| one.source == held.source);
        if shown {
            return Ok(Some(SentView {
                sent: Some(held.game),
            }));
        }
        // Its sender may see more than the account of the television.
        if let Some(held) = self.sends.take(session, &held.game.id, false) {
            self.finish_there(asker, &held, End::NotShown).await;
        }
        Ok(Some(SentView::default()))
    }

    /// What the television whose session is `session` says of the game `id`;
    /// `false` when that no longer waits there.
    pub async fn sent_answered(
        &self,
        asker: &Asker,
        session: &str,
        id: &str,
        answer: SentAnswer,
    ) -> bool {
        let end = match answer {
            SentAnswer::Play => {
                let accepted = {
                    let mut sends = self.sends.lock();
                    let held = sends.get_mut(session).filter(|held| {
                        held.game.id == id && !held.accepted && held.until > Instant::now()
                    });
                    held.map(|held| {
                        held.accepted = true;
                        held.until = Instant::now() + held.opens_within;
                        held.clone()
                    })
                };
                let Some(held) = accepted else {
                    return false;
                };
                if let Some(id) = OperationId::parse(id) {
                    let said = held.said("games.send.opening");
                    self.operations.set(
                        &id,
                        OperationState::Running,
                        Some(said),
                        None,
                        time::now_unix(),
                    );
                }
                return true;
            }
            SentAnswer::NotNow => End::NotNow,
            SentAnswer::Opened => End::Opened,
            SentAnswer::NotOpened => End::NotOpened,
        };
        // Whether it opened is said of what was accepted, and of nothing else.
        let after_yes = end != End::NotNow;
        let Some(held) = self.sends.take(session, id, after_yes) else {
            return false;
        };
        if let (End::Opened, Some(play), Some(who)) = (end, &held.play, asker.principal()) {
            self.started(who, play, &held.source).await;
        }
        self.finish_there(asker, &held, end).await;
        true
    }

    /// Ends `held` as the account signed in on its television.
    async fn finish_there(&self, asker: &Asker, held: &Sending, end: End) {
        let Some(audit) = &self.audit_log else {
            return;
        };
        let actor = asker
            .principal()
            .map_or(held.actor.as_str(), |who| who.name.as_str());
        finish(&self.operations, audit, held, end, actor).await;
    }
}

#[cfg(test)]
mod tests;
