//! Who asked for a title through paapeOS, and what else they wanted with it.
//!
//! The request manager answers to paapeOS's own key, so it can neither say
//! which person asked nor whether one may take a request back: paapeOS keeps
//! that itself, one small record a request (ADR 62). From it come cancelling,
//! which is for who asked and for an operator, and the subtitle asked for
//! with the title, searched for once when all of it arrived.

use crate::media_requests::RequestError;
use crate::Service;
use paapeos_core::access::Subject;
use paapeos_core::credentials::holder;
use paapeos_core::media_requests::{
    Askable, Followed, Kind, Progress, Spoken, SubtitleState, Tracked, Wanted, WithSubtitle,
    Withdrawn,
};
use paapeos_core::media_subtitles::{Asked, Selection as Subtitle, Subtitled, Work, WorkKind};
use paapeos_core::model::{AuditOutcome, Principal, Role};
use paapeos_core::ports::{ProviderError, ProviderResult, RequestProvider, Sourced, StateStore};
use paapeos_core::roster::state_key;
use paapeos_core::service::Capability;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Instant;

/// The audit name of taking a request back.
pub const CANCEL_AUDIT: &str = "media.request.cancel";
/// Where the records are kept: `media/requests/<source>/<request>`. Whom to
/// tell of a request is another record (`media_told`), which goes once its end
/// was told, while this one still holds the subtitle.
const ASKED: &str = "media/requests/";
/// How many are kept, and for how long.
const KEPT: usize = 500;
const KEPT_SECS: u64 = 90 * 24 * 60 * 60;
/// How long a title that arrived may take to be known to the subtitle
/// manager, which reads it from the media manager.
const PATIENCE_SECS: u64 = 6 * 60 * 60;
/// How many episodes are looked at in one round.
const EPISODES_A_ROUND: usize = 12;

/// One request made through paapeOS.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Remembered {
    /// Who asked, by the key that is theirs alone ([`state_key`]).
    person: String,
    /// Their name and role then, and whether the roster knew them.
    name: String,
    role: Role,
    listed: bool,
    kind: Kind,
    /// The manager's identifier of the title.
    id: u64,
    /// When, in seconds.
    at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    subtitle: Option<Wish>,
}

/// The subtitle asked for with a title.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Wish {
    /// The subtitle manager, and the language as it writes it.
    source: String,
    code: String,
    state: SubtitleState,
    /// How many of the title's works are done with: a film is one, a series
    /// each of its episodes.
    #[serde(default)]
    done: usize,
    /// Since when the title is here and the subtitle manager does not say so.
    #[serde(default)]
    since: Option<u64>,
    /// A search found nothing; one could not be made.
    #[serde(default)]
    missed: bool,
    #[serde(default)]
    broke: bool,
}

impl Wish {
    fn goes_on(&self) -> bool {
        matches!(
            self.state,
            SubtitleState::Waiting | SubtitleState::Searching
        )
    }

    /// One work is over; the next is looked at.
    fn pass(&mut self, ended: Asked) {
        match ended {
            Asked::NotFound => self.missed = true,
            Asked::Failed => self.broke = true,
            Asked::Found | Asked::Searching => {}
        }
        self.done += 1;
        self.state = SubtitleState::Waiting;
    }

    fn told(&self) -> WithSubtitle {
        WithSubtitle {
            code: self.code.clone(),
            // Between two episodes the search goes on.
            state: if self.state == SubtitleState::Waiting && self.done > 0 {
                SubtitleState::Searching
            } else {
                self.state
            },
        }
    }
}

fn key(source: &str, request: &str) -> String {
    format!("{ASKED}{source}/{request}")
}

/// Whether this can be the identifier of a request, and so part of a key.
fn valid_request(request: &str) -> bool {
    (1..=20).contains(&request.len()) && request.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

async fn read(store: &dyn StateStore, key: &str) -> Option<Remembered> {
    serde_json::from_slice(&store.get(key).await.ok()??).ok()
}

async fn write(store: &dyn StateStore, key: &str, record: &Remembered) -> ProviderResult<()> {
    let bytes = serde_json::to_vec(record)
        .map_err(|error| ProviderError::Invalid(format!("a request's record: {error}")))?;
    store.put(key, bytes).await
}

/// Every record, with its key.
async fn all(store: &dyn StateStore) -> ProviderResult<Vec<(String, Remembered)>> {
    let mut found = Vec::new();
    for key in store.keys(ASKED).await? {
        if let Some(record) = read(store, &key).await {
            found.push((key, record));
        }
    }
    Ok(found)
}

/// Leaves room for one more: what is too old goes, then the oldest.
async fn prune(store: &dyn StateStore, now: u64) -> ProviderResult<()> {
    let mut kept = all(store).await?;
    kept.sort_by_key(|(_, record)| record.at);
    let old = kept
        .iter()
        .take_while(|(_, record)| now.saturating_sub(record.at) > KEPT_SECS)
        .count();
    let drop = old.max((kept.len() + 1).saturating_sub(KEPT));
    for (key, _) in kept.iter().take(drop) {
        store.delete(key).await?;
    }
    Ok(())
}

/// What there is to look for: the film, or each episode of the seasons that
/// were asked for.
async fn works(
    provider: &dyn RequestProvider,
    found: &Tracked,
    id: u64,
) -> ProviderResult<Vec<Work>> {
    let title = provider.wanted_title(found.kind, id).await?;
    let film = Work {
        kind: WorkKind::Film,
        tmdb: Some(id),
        tvdb: None,
        imdb: title.imdb,
        season: None,
        episode: None,
    };
    if found.kind == Kind::Movie {
        return Ok(vec![film]);
    }
    Ok(title
        .seasons
        .iter()
        .filter(|season| found.seasons.is_empty() || found.seasons.contains(&season.number))
        .flat_map(|season| (1..=season.episodes.unwrap_or(0)).map(|n| (season.number, n)))
        .map(|(season, episode)| Work {
            kind: WorkKind::Episode,
            tvdb: found.tvdb.or(title.tvdb),
            season: Some(season),
            episode: Some(episode),
            ..film.clone()
        })
        .collect())
}

fn has(subtitled: &Subtitled, code: &str) -> bool {
    subtitled
        .has
        .iter()
        .any(|language| language.code == code && !language.forced)
}

impl Service {
    fn request_source(&self, source: &str) -> Option<&Sourced<dyn RequestProvider>> {
        self.providers
            .requests
            .iter()
            .find(|provider| provider.request_id() == Some(source))
    }

    /// The person who holds `who`, by the key that is theirs alone, and
    /// whether the roster knows them.
    pub(crate) fn person_of(&self, who: &Principal) -> (String, bool) {
        let name = holder(&who.name);
        match self.in_roster(name) {
            Some((generation, _)) => (state_key(name, generation), true),
            None => (name.to_owned(), false),
        }
    }

    fn in_roster(&self, name: &str) -> Option<(u64, Role)> {
        self.notifier()?.readers().known(name)
    }

    /// The languages `who` may ask a subtitle in together with a title, each
    /// with the manager that takes it. None without a state store: the wish
    /// has to outlive the page it was made on.
    async fn subtitle_choices(&self, who: &Principal) -> Vec<(String, Spoken)> {
        if self.state_store.is_none() {
            return Vec::new();
        }
        let mut choices: Vec<(String, Spoken)> = Vec::new();
        for source in &self.providers.subtitles {
            let Some(id) = source.subtitle_id() else {
                continue;
            };
            let may = self.may_request(who, None, Some(&source.source), Capability::Subtitles)
                && self.operates(&source.source, Capability::Subtitles);
            if !may {
                continue;
            }
            let Ok(languages) = self.timed(source.languages()).await else {
                continue;
            };
            for language in languages {
                if choices.iter().all(|(_, known)| known.code != language.code) {
                    let spoken = Spoken {
                        code: language.code,
                        name: language.name,
                    };
                    choices.push((id.to_owned(), spoken));
                }
            }
        }
        choices
    }

    /// Whether some subtitle may be asked for together with a title.
    pub(crate) async fn offers_subtitles(&self, who: &Principal) -> bool {
        !self.subtitle_choices(who).await.is_empty()
    }

    /// The wish for a subtitle in `language`; `None` when no manager open to
    /// `who` offers it.
    pub(crate) async fn wish(&self, who: &Principal, language: &str) -> Option<Wish> {
        let (source, spoken) = self
            .subtitle_choices(who)
            .await
            .into_iter()
            .find(|(_, spoken)| spoken.code == language)?;
        Some(Wish {
            source,
            code: spoken.code,
            state: SubtitleState::Waiting,
            done: 0,
            since: None,
            missed: false,
            broke: false,
        })
    }

    /// One title of a request manager with what the caller may choose when
    /// asking for it: the seasons, and the language of a subtitle. `item` is
    /// a [`Wanted`] title. Only a verified, live device session may be passed
    /// as device.
    ///
    /// # Errors
    ///
    /// Only who may search, a member in their view; an unknown source or
    /// title; [`ProviderError::Unsupported`] when the manager tells no
    /// titles; or a provider failure.
    pub async fn media_askable(
        &self,
        who: &Principal,
        device: Option<&str>,
        source: &str,
        item: &str,
    ) -> ProviderResult<Askable> {
        if !self.browses_media(who.role) {
            return Err(ProviderError::Unauthorized("sign in first".into()));
        }
        let missing = || ProviderError::NotFound("no such title".into());
        let wanted: Wanted = item.parse().map_err(|_| missing())?;
        let provider = self.request_source(source).ok_or_else(missing)?;
        let can_request =
            self.may_request(who, device, Some(&provider.source), Capability::Requests)
                && self.operates(&provider.source, Capability::Requests);
        let choices = async {
            if can_request {
                self.subtitle_choices(who).await
            } else {
                Vec::new()
            }
        };
        let read = self.timed(provider.wanted_title(wanted.kind, wanted.id));
        let (title, choices) = tokio::join!(read, choices);
        let mut title = title?;
        self.show_title(who, source, &mut title);
        Ok(Askable {
            title,
            can_request,
            subtitles: choices.into_iter().map(|(_, spoken)| spoken).collect(),
        })
    }

    /// Writes down who made the request `request` of `source`. Without a
    /// state store nobody is remembered.
    pub(crate) async fn remember(
        &self,
        who: &Principal,
        source: &str,
        request: &str,
        (kind, id): (Kind, u64),
        subtitle: Option<Wish>,
        now: u64,
    ) -> ProviderResult<()> {
        let Some(store) = self.state_store.as_deref() else {
            return Ok(());
        };
        if !valid_request(request) {
            return Err(ProviderError::Invalid("an unusual request id".into()));
        }
        prune(store, now).await?;
        let (person, listed) = self.person_of(who);
        let record = Remembered {
            person,
            name: holder(&who.name).to_owned(),
            role: who.role,
            listed,
            kind,
            id,
            at: now,
            subtitle,
        };
        write(store, &key(source, request), &record).await
    }

    async fn remembered(&self, source: &str, request: &str) -> Option<Remembered> {
        if !valid_request(request) {
            return None;
        }
        read(self.state_store.as_deref()?, &key(source, request)).await
    }

    /// Gives each request what paapeOS itself knows of it: the subtitle asked
    /// for with it, and whether `who` may take it back.
    pub(crate) async fn add_what_is_ours(&self, who: &Principal, items: &mut [Followed]) {
        let (person, _) = self.person_of(who);
        for item in items {
            let Some((source, request)) = item.id.split_once('/') else {
                continue;
            };
            let record = self.remembered(source, request).await;
            let theirs = record.as_ref().is_some_and(|one| one.person == person);
            item.can_cancel = item.state.is_open()
                && self.audit_log.is_some()
                && self.request_source(source).is_some_and(|provider| {
                    provider.withdraws() && self.may_cancel(who, &provider.source, theirs)
                });
            item.subtitle = record.and_then(|one| one.subtitle).map(|wish| wish.told());
        }
    }

    /// Whether `who` takes back a request that is `theirs`, or anybody's as
    /// an operator; either way only with the actions of the source.
    fn may_cancel(&self, who: &Principal, source: &str, theirs: bool) -> bool {
        (theirs || who.role.may_act()) && self.operates(source, Capability::Requests)
    }

    /// Takes the request `request` of `source` back: only who asked for it,
    /// or an operator, and only while nothing of it arrived. Nothing that was
    /// downloaded is deleted.
    ///
    /// # Errors
    ///
    /// [`RequestError::Missing`] for a request that does not exist and for
    /// one that is not the caller's, alike; [`RequestError::Finished`] once
    /// something arrived or it was refused; unconfirmed, throttled, no
    /// answer, or audit failure.
    pub async fn cancel_media_request(
        &self,
        who: &Principal,
        source: &str,
        request: &str,
        confirm: bool,
    ) -> Result<(), RequestError> {
        let short = |text: &str| text.escape_default().take(80).collect::<String>();
        let target = format!("{} {}", short(source), short(request));
        let note = |outcome| self.note(who, CANCEL_AUDIT, &target, outcome);
        let refused = |why: &str| note(AuditOutcome::Refused(why.into()));
        self.admit_ask(who, CANCEL_AUDIT, &target).await?;
        if !confirm {
            refused("unconfirmed").await?;
            return Err(RequestError::Invalid);
        }
        let provider = self
            .request_source(source)
            .filter(|_| self.browses_media(who.role));
        let record = self.remembered(source, request).await;
        let theirs = record.is_some_and(|one| one.person == self.person_of(who).0);
        // The same answer, and the same silence, for a request of somebody
        // else and for one that does not exist.
        let Some(provider) = provider
            .filter(|provider| provider.withdraws())
            .filter(|provider| self.may_cancel(who, &provider.source, theirs))
            .filter(|_| valid_request(request))
        else {
            refused("no such request of theirs").await?;
            return Err(RequestError::Missing);
        };
        note(AuditOutcome::Requested).await?;
        let (outcome, answer) = match self.timed(provider.withdraw(request)).await {
            Ok(Withdrawn::Done) => (AuditOutcome::Succeeded, Ok(())),
            Ok(Withdrawn::Finished) => (
                AuditOutcome::Refused("something of it arrived, or it was refused".into()),
                Err(RequestError::Finished),
            ),
            Err(ProviderError::NotFound(_)) => (
                AuditOutcome::Refused("no such request".into()),
                Err(RequestError::Missing),
            ),
            Err(_) => (
                AuditOutcome::Failed("cancelling unconfirmed by provider".into()),
                Err(RequestError::Upstream),
            ),
        };
        if matches!(answer, Ok(()) | Err(RequestError::Missing)) {
            if let Some(store) = &self.state_store {
                if let Err(error) = store.delete(&key(source, request)).await {
                    tracing::warn!(%error, "a request taken back could not be forgotten");
                }
            }
            self.tell_no_more(source, request).await;
        }
        note(outcome).await?;
        answer
    }

    /// Looks whether a title somebody wanted with a subtitle arrived, and
    /// then has it searched for once, as the person who asked. Asks nobody
    /// while none is waited for. Only the whole service does this.
    pub async fn media_arrivals(self: &Arc<Self>, now: u64) {
        let Some(store) = self.state_store.as_deref() else {
            return;
        };
        let waiting: Vec<(String, Remembered)> = match all(store).await {
            Ok(all) => all
                .into_iter()
                .filter(|(_, record)| record.subtitle.as_ref().is_some_and(Wish::goes_on))
                .collect(),
            Err(error) => {
                tracing::warn!(%error, "what was asked for could not be read");
                return;
            }
        };
        let place = |key: &str| {
            let (source, request) = key.strip_prefix(ASKED)?.split_once('/')?;
            Some((source.to_owned(), request.to_owned()))
        };
        let sources: BTreeSet<String> = waiting
            .iter()
            .filter_map(|(key, _)| Some(place(key)?.0))
            .collect();
        for source in sources {
            let Some(provider) = self.request_source(&source) else {
                continue;
            };
            let Ok(tracked) = self.timed(provider.tracked()).await else {
                continue;
            };
            for (key, record) in &waiting {
                let Some((from, request)) = place(key) else {
                    continue;
                };
                let arrived = tracked.iter().find(|one| {
                    from == source && one.id == request && one.state == Progress::Available
                });
                if let Some(found) = arrived {
                    let mut record = record.clone();
                    let step = self.search_with_it(provider, key, &mut record, found, now);
                    if let Err(error) = step.await {
                        tracing::warn!(%error, "the subtitle asked for with a title waits");
                    }
                }
            }
        }
    }

    /// The next step of the subtitle of a title that is here. What is about
    /// to be asked is written down before, so that nothing is asked twice.
    async fn search_with_it(
        self: &Arc<Self>,
        provider: &Sourced<dyn RequestProvider>,
        key: &str,
        record: &mut Remembered,
        found: &Tracked,
        now: u64,
    ) -> ProviderResult<()> {
        let Some(store) = self.state_store.as_deref() else {
            return Ok(());
        };
        let who = self.still_there(record);
        let id = record.id;
        let Some(mut wish) = record.subtitle.clone() else {
            return Ok(());
        };
        let mut keep = async |wish: &Wish| {
            record.subtitle = Some(wish.clone());
            write(store, key, record).await
        };
        let view = who
            .as_ref()
            .map(|who| self.viewed(&self.visible_to(&Subject::person(who))));
        let manager = view.as_ref().and_then(|view| {
            let mut managers = view.providers.subtitles.iter();
            managers.find(|one| one.subtitle_id() == Some(wish.source.as_str()))
        });
        let (Some(who), Some(view), Some(manager)) = (&who, &view, manager) else {
            wish.state = SubtitleState::Failed;
            return keep(&wish).await;
        };
        let works = self
            .timed(works(provider.provider.as_ref(), found, id))
            .await?;
        // The manager does not say which episodes there are.
        if works.is_empty() {
            wish.state = SubtitleState::Failed;
            return keep(&wish).await;
        }
        for _ in 0..EPISODES_A_ROUND {
            let Some(work) = works.get(wish.done) else {
                wish.state = match (wish.broke, wish.missed) {
                    (true, _) => SubtitleState::Failed,
                    (_, true) => SubtitleState::NotFound,
                    _ => SubtitleState::Found,
                };
                return keep(&wish).await;
            };
            if wish.state == SubtitleState::Searching {
                let asked = self.subtitle_asks.of(&wish.source, work, Instant::now());
                let ended = match asked.iter().find(|ask| ask.code == wish.code) {
                    Some(ask) if ask.state == Asked::Searching => return Ok(()),
                    Some(ask) => ask.state,
                    // The server started again meanwhile: the title says it.
                    None if has(&self.timed(manager.subtitles_of(work)).await?, &wish.code) => {
                        Asked::Found
                    }
                    None => Asked::NotFound,
                };
                wish.pass(ended);
                keep(&wish).await?;
                continue;
            }
            match self.timed(manager.subtitles_of(work)).await {
                Ok(subtitled) if has(&subtitled, &wish.code) => wish.pass(Asked::Found),
                Ok(subtitled) if subtitled.known => {
                    wish.state = SubtitleState::Searching;
                    keep(&wish).await?;
                    let selection = Subtitle {
                        work: work.clone(),
                        language: wish.code.clone(),
                        confirm: true,
                    };
                    match view.ask_subtitle(who, None, &wish.source, &selection).await {
                        Ok(_) => return Ok(()),
                        // Nothing was started: it is asked in the next round.
                        Err(RequestError::Action(crate::ActionError::TooMany { .. })) => {
                            wish.state = SubtitleState::Waiting;
                        }
                        Err(_) => wish.state = SubtitleState::Failed,
                    }
                    return keep(&wish).await;
                }
                _ => {
                    let since = *wish.since.get_or_insert(now);
                    if now.saturating_sub(since) < PATIENCE_SECS {
                        return keep(&wish).await;
                    }
                    wish.pass(Asked::Failed);
                }
            }
        }
        keep(&wish).await
    }

    /// The person of `record` with the role they have now; `None` for one the
    /// roster knew and does not any more.
    fn still_there(&self, record: &Remembered) -> Option<Principal> {
        let role = match self.in_roster(&record.name) {
            Some((generation, role)) if state_key(&record.name, generation) == record.person => {
                role
            }
            None if !record.listed => record.role,
            _ => return None,
        };
        Some(Principal {
            name: record.name.clone(),
            role,
        })
    }
}

#[cfg(test)]
mod tests;
