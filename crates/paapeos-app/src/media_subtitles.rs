//! Which subtitles a film or an episode has, and asking a subtitle manager
//! for one. Whoever browses media reads; asking follows the rules of a media
//! request: an operator, whom a rule of access grants the actions of the
//! source (ADR 49), or a device enabled the older way. The search goes on
//! after the call returned, and how it ended is read with the subtitles.

use crate::media_requests::RequestError;
use crate::{ActionError, Admission, Service};
use futures::future::join_all;
use paapeos_core::events::EventKind;
use paapeos_core::media_subtitles::{
    Ask, Asked, Listing, Selection, Source, Subtitled, Work, WorkKind,
};
use paapeos_core::model::{time, AuditEvent, AuditOutcome, Principal};
use paapeos_core::ports::{ProviderError, ProviderResult};
use paapeos_core::service::Capability;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// The audit name of asking for a subtitle, and of how the search ended.
pub const SUBTITLE_AUDIT: &str = "media.subtitle";
/// The longest a search is waited for.
const SEARCH_LIMIT: Duration = Duration::from_secs(120);
/// How long what was asked for is told.
const KEPT_FOR: Duration = Duration::from_secs(3600);
/// How many of them are kept at once.
const KEPT_MAX: usize = 64;

/// The subtitles asked for in the last hour, newest last. Shared by every
/// view of the service.
#[derive(Default)]
pub(crate) struct Asks(Mutex<Kept>);

#[derive(Default)]
struct Kept {
    next: u64,
    asks: Vec<Entry>,
}

struct Entry {
    id: u64,
    source: String,
    work: Work,
    language: String,
    state: Asked,
    at: Instant,
}

/// What [`Asks::begin`] says of a new search.
enum Begin {
    /// It may start.
    Started(Place),
    /// The same one is going on.
    Going,
    /// Too many go on at once.
    Full,
}

/// The place of one search. Dropped before its end, it leaves no trace: a
/// search that never started is not shown as one that goes on.
struct Place {
    asks: Arc<Asks>,
    id: u64,
}

impl Place {
    fn end(self, state: Asked) {
        let mut kept = self.asks.lock();
        if let Some(entry) = kept.asks.iter_mut().find(|entry| entry.id == self.id) {
            entry.state = state;
            entry.at = Instant::now();
        }
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let id = self.id;
        self.asks
            .lock()
            .asks
            .retain(|entry| entry.id != id || entry.state != Asked::Searching);
    }
}

impl Asks {
    fn lock(&self) -> MutexGuard<'_, Kept> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn begin(self: &Arc<Self>, source: &str, work: &Work, language: &str, now: Instant) -> Begin {
        let mut kept = self.lock();
        kept.forget(now);
        let same = |entry: &Entry| {
            entry.source == source && entry.language == language && entry.work.is_same(work)
        };
        if kept
            .asks
            .iter()
            .any(|entry| same(entry) && entry.state == Asked::Searching)
        {
            return Begin::Going;
        }
        kept.asks.retain(|entry| !same(entry));
        if kept.asks.len() >= KEPT_MAX {
            let ended = |entry: &Entry| entry.state != Asked::Searching;
            let Some(oldest) = kept.asks.iter().position(ended) else {
                return Begin::Full;
            };
            kept.asks.remove(oldest);
        }
        let id = kept.next;
        kept.next += 1;
        kept.asks.push(Entry {
            id,
            source: source.to_owned(),
            work: work.clone(),
            language: language.to_owned(),
            state: Asked::Searching,
            at: now,
        });
        Begin::Started(Place {
            asks: self.clone(),
            id,
        })
    }

    /// What was asked of `source` for `work`, newest first.
    pub(crate) fn of(&self, source: &str, work: &Work, now: Instant) -> Vec<Ask> {
        let mut kept = self.lock();
        kept.forget(now);
        kept.asks
            .iter()
            .rev()
            .filter(|entry| entry.source == source && entry.work.is_same(work))
            .map(|entry| Ask {
                code: entry.language.clone(),
                state: entry.state,
            })
            .collect()
    }
}

impl Kept {
    fn forget(&mut self, now: Instant) {
        self.asks
            .retain(|entry| now.saturating_duration_since(entry.at) < KEPT_FOR);
    }
}

/// What the audit log calls an ask: the source, the ids and the language,
/// never the title.
fn target(source: &str, selection: &Selection) -> String {
    let work = &selection.work;
    let mut target = source.escape_default().take(80).collect::<String>();
    target.push_str(match work.kind {
        WorkKind::Film => " film",
        WorkKind::Episode => " episode",
    });
    let ids = [
        ("tmdb", work.tmdb.map(|id| id.to_string())),
        ("tvdb", work.tvdb.map(|id| id.to_string())),
        ("imdb", work.imdb.clone()),
    ];
    for (name, id) in ids {
        if let Some(id) = id {
            let id: String = id.escape_default().take(20).collect();
            target.push_str(&format!(" {name}:{id}"));
        }
    }
    if let (WorkKind::Episode, Some(season), Some(episode)) = (work.kind, work.season, work.episode)
    {
        target.push_str(&format!(" s{season}e{episode}"));
    }
    let language: String = selection.language.escape_default().take(8).collect();
    format!("{target} {language}")
}

fn audit_event(who: &Principal, target: &str, outcome: AuditOutcome) -> AuditEvent {
    AuditEvent {
        id: String::new(),
        via: None,
        reason: None,
        actor: who.name.clone(),
        at: time::rfc3339(time::now_unix()),
        action: SUBTITLE_AUDIT.into(),
        target: target.to_owned(),
        operation: None,
        outcome,
    }
}

impl Service {
    /// The subtitles of `work`, from every subtitle manager the caller may
    /// read, with what was asked for lately. Only a verified, live device
    /// session may be passed as `device`.
    ///
    /// # Errors
    ///
    /// Only who browses media may read, and `work` must name one work.
    pub async fn subtitles_of(
        &self,
        who: &Principal,
        device: Option<&str>,
        work: &Work,
    ) -> ProviderResult<Listing> {
        if !self.browses_media(who.role) {
            return Err(ProviderError::Unauthorized("sign in first".into()));
        }
        if !work.is_valid() {
            return Err(ProviderError::Invalid(
                "a film needs an id; an episode an id, a season and a number".into(),
            ));
        }
        let sources = self.providers.subtitles.iter().filter_map(|source| {
            let id = source.subtitle_id()?.to_owned();
            Some(async move {
                let answer = tokio::time::timeout(self.limit, source.subtitles_of(work)).await;
                let (subtitled, error) = match answer {
                    Ok(Ok(subtitled)) => (subtitled, None),
                    Ok(Err(error)) => (Subtitled::default(), Some(error.message().to_owned())),
                    Err(_) => (Subtitled::default(), Some("timed out".to_owned())),
                };
                Source {
                    name: source.name(),
                    subtitled,
                    // Read last: a search that ended meanwhile is told.
                    asks: self.subtitle_asks.of(&id, work, Instant::now()),
                    can_ask: self.may_request(
                        who,
                        device,
                        Some(&source.source),
                        Capability::Subtitles,
                    ) && self.operates(&source.source, Capability::Subtitles),
                    error,
                    id,
                }
            })
        });
        Ok(Listing {
            sources: join_all(sources).await,
        })
    }

    /// Ask `source` for the best subtitle it finds. Answers at once: the end
    /// is in the `asks` of [`Service::subtitles_of`]. While the same one is
    /// being searched, no other search starts and nothing more is recorded.
    ///
    /// # Errors
    ///
    /// Refused, invalid, throttled, unknown source, or audit failure.
    pub async fn ask_subtitle(
        &self,
        who: &Principal,
        device: Option<&str>,
        source: &str,
        selection: &Selection,
    ) -> Result<Asked, RequestError> {
        let not_audited = || {
            RequestError::Action(ActionError::NotAudited(
                "subtitle request audit unavailable".into(),
            ))
        };
        let Some(audit) = &self.audit_log else {
            return Err(not_audited());
        };
        let target = target(source, selection);
        let record = |outcome| {
            let event = audit_event(who, &target, outcome);
            async move {
                audit
                    .record(event.clone())
                    .await
                    .map_err(|_| not_audited())?;
                self.ran(&event).await;
                Ok::<(), RequestError>(())
            }
        };
        let refused = |why: &str| record(AuditOutcome::Refused(why.into()));
        match self
            .throttle
            .admit(&who.name, self.action_limit, Instant::now())
        {
            Admission::Allowed => {}
            Admission::FirstOver(retry_after) => {
                refused("request limit exceeded").await?;
                return Err(RequestError::Action(ActionError::TooMany { retry_after }));
            }
            Admission::Over(retry_after) => {
                return Err(RequestError::Action(ActionError::TooMany { retry_after }))
            }
        }
        let provider = self
            .providers
            .subtitles
            .iter()
            .find(|p| p.subtitle_id() == Some(source));
        let id = provider.map(|p| p.source.as_str());
        if !self.may_request(who, device, id, Capability::Subtitles) {
            refused("subtitles not granted").await?;
            return Err(RequestError::Forbidden);
        }
        let language = selection.language.to_ascii_lowercase();
        if !selection.confirm
            || !selection.work.is_valid()
            || !(2..=3).contains(&language.len())
            || !language.bytes().all(|letter| letter.is_ascii_lowercase())
        {
            refused("invalid or unconfirmed selection").await?;
            return Err(RequestError::Invalid);
        }
        let Some(provider) = provider else {
            refused("unknown source").await?;
            return Err(RequestError::Missing);
        };
        if !self.operates(&provider.source, Capability::Subtitles) {
            refused("source granted for reading").await?;
            return Err(RequestError::Forbidden);
        }
        let begun = self
            .subtitle_asks
            .begin(source, &selection.work, &language, Instant::now());
        let place = match begun {
            Begin::Started(place) => place,
            Begin::Going => return Ok(Asked::Searching),
            Begin::Full => {
                refused("too many searches at once").await?;
                return Err(RequestError::Action(ActionError::TooMany {
                    retry_after: SEARCH_LIMIT,
                }));
            }
        };
        record(AuditOutcome::Requested).await?;

        let (provider, work) = (provider.provider.clone(), selection.work.clone());
        let (audit, events) = (audit.clone(), self.events.clone());
        let (who, target) = (who.clone(), target.clone());
        let search = async move {
            let answer =
                tokio::time::timeout(SEARCH_LIMIT, provider.ask_subtitle(&work, &language)).await;
            let (state, outcome) = match answer {
                Ok(Ok(Asked::Found)) => (Asked::Found, AuditOutcome::Succeeded),
                Ok(Ok(Asked::NotFound)) => (
                    Asked::NotFound,
                    AuditOutcome::Failed("no subtitle was found".into()),
                ),
                Ok(Ok(Asked::Searching | Asked::Failed)) => (
                    Asked::Failed,
                    AuditOutcome::Failed("the search did not end".into()),
                ),
                Ok(Err(error)) => (
                    Asked::Failed,
                    AuditOutcome::Failed(error.message().to_owned()),
                ),
                Err(_) => (
                    Asked::Failed,
                    AuditOutcome::Failed(format!(
                        "the search had not ended after {} s",
                        SEARCH_LIMIT.as_secs()
                    )),
                ),
            };
            let event = audit_event(&who, &target, outcome);
            // The search is over whether or not its end can be written down.
            let _ = audit.record(event.clone()).await;
            place.end(state);
            if let Some(events) = events {
                let _ = events
                    .publish(EventKind::ActionRan {
                        action: event.action,
                        target: event.target,
                        actor: event.actor,
                        outcome: event.outcome,
                    })
                    .await;
            }
        };
        // Its end is audited as the request that asked for it (ADR 22).
        let context = crate::audit::current();
        tokio::spawn(async move {
            match context {
                Some(context) => crate::audit::within(context, search).await,
                None => search.await,
            }
        });
        Ok(Asked::Searching)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit::{stamped, within, AuditContext};
    use crate::ActionLimit;
    use paapeos_core::async_trait;
    use paapeos_core::media_subtitles::Language;
    use paapeos_core::model::{AuditVia, Role, Subtitles};
    use paapeos_core::ports::{AuditLog, Providers, Sourced, SubtitleProvider};
    use paapeos_store::MemoryStore;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use tokio::sync::Semaphore;

    /// A manager whose searches end when the test lets them.
    struct Manager {
        gate: Semaphore,
        searches: AtomicUsize,
        found: AtomicBool,
        end: ProviderResult<Asked>,
    }

    fn language(code: &str) -> Language {
        Language {
            code: code.into(),
            name: code.into(),
            forced: false,
            hi: false,
        }
    }

    #[async_trait]
    impl SubtitleProvider for Manager {
        fn name(&self) -> String {
            "Subtitles".into()
        }
        async fn subtitles(&self) -> ProviderResult<Subtitles> {
            Err(ProviderError::Unsupported("none".into()))
        }
        fn subtitle_id(&self) -> Option<&str> {
            Some("subs")
        }
        async fn subtitles_of(&self, work: &Work) -> ProviderResult<Subtitled> {
            if work.tvdb != Some(12345) {
                return Ok(Subtitled::default());
            }
            let (has, missing) = if self.found.load(Ordering::SeqCst) {
                (vec![language("en"), language("pt")], vec![])
            } else {
                (vec![language("en")], vec![language("pt")])
            };
            Ok(Subtitled {
                known: true,
                has,
                missing,
            })
        }
        async fn ask_subtitle(&self, _: &Work, language: &str) -> ProviderResult<Asked> {
            assert_eq!(language, "pt");
            self.searches.fetch_add(1, Ordering::SeqCst);
            self.gate.acquire().await.unwrap().forget();
            if self.end == Ok(Asked::Found) {
                self.found.store(true, Ordering::SeqCst);
            }
            self.end.clone()
        }
    }

    fn lab(end: ProviderResult<Asked>) -> (Service, Arc<Manager>, Arc<MemoryStore>) {
        let manager = Arc::new(Manager {
            gate: Semaphore::new(0),
            searches: AtomicUsize::new(0),
            found: AtomicBool::new(false),
            end,
        });
        let store = Arc::new(MemoryStore::default());
        let providers = Providers {
            subtitles: vec![Sourced::new("subs", manager.clone())],
            ..Providers::default()
        };
        let service = Service::new(providers, Vec::new(), Duration::from_millis(500))
            .with_audit(stamped(store.clone()));
        (service, manager, store)
    }

    fn who(role: Role) -> Principal {
        Principal {
            name: "ana".into(),
            role,
        }
    }

    fn selection() -> Selection {
        serde_json::from_value(serde_json::json!({
            "kind": "episode", "tvdb": 12345, "season": 2, "episode": 3,
            "language": "pt", "confirm": true,
        }))
        .unwrap()
    }

    async fn asks(service: &Service) -> Vec<Ask> {
        let listing = service
            .subtitles_of(&who(Role::Viewer), None, &selection().work)
            .await
            .unwrap();
        listing.sources[0].asks.clone()
    }

    /// Lets the search end and waits until it is told.
    async fn ended(service: &Service, manager: &Manager) -> Asked {
        manager.gate.add_permits(1);
        for _ in 0..500 {
            let state = asks(service).await[0].state;
            if state != Asked::Searching {
                return state;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("the search did not end");
    }

    async fn audited(store: &MemoryStore) -> Vec<AuditEvent> {
        let mut events = store.recent(100).await.unwrap();
        events.reverse();
        events
    }

    #[tokio::test]
    async fn an_ask_is_answered_at_once_and_its_end_is_read_later() {
        let (service, manager, store) = lab(Ok(Asked::Found));
        let operator = who(Role::Operator);
        let context = AuditContext::new(AuditVia::Api, Some("for tonight"));
        let wanted = selection();
        let ask = service.ask_subtitle(&operator, None, "subs", &wanted);
        assert_eq!(within(context, ask).await.unwrap(), Asked::Searching);
        assert_eq!(
            asks(&service).await,
            [Ask {
                code: "pt".into(),
                state: Asked::Searching
            }]
        );

        // The same one again, by another of its ids too, starts nothing.
        let mut again = selection();
        again.work.imdb = Some("tt0000007".into());
        let answer = service.ask_subtitle(&operator, None, "subs", &again).await;
        assert_eq!(answer.unwrap(), Asked::Searching);

        assert_eq!(ended(&service, &manager).await, Asked::Found);
        assert_eq!(manager.searches.load(Ordering::SeqCst), 1);
        let listing = service
            .subtitles_of(&operator, None, &selection().work)
            .await
            .unwrap();
        assert_eq!(
            listing.sources[0].subtitled.has,
            [language("en"), language("pt")]
        );
        assert!(listing.sources[0].can_ask);

        let events = audited(&store).await;
        let outcomes: Vec<&str> = events.iter().map(|event| event.outcome.slug()).collect();
        assert_eq!(outcomes, ["requested", "succeeded"]);
        for event in &events {
            assert_eq!(event.action, SUBTITLE_AUDIT);
            assert_eq!(event.target, "subs episode tvdb:12345 s2e3 pt");
            assert_eq!(event.reason.as_deref(), Some("for tonight"));
        }
    }

    #[tokio::test]
    async fn none_found_and_a_failure_are_told_apart() {
        let broken = Err(ProviderError::Unreachable("connection failed".into()));
        for (end, state) in [
            (Ok(Asked::NotFound), Asked::NotFound),
            (broken, Asked::Failed),
        ] {
            let (service, manager, store) = lab(end);
            service
                .ask_subtitle(&who(Role::Operator), None, "subs", &selection())
                .await
                .unwrap();
            assert_eq!(ended(&service, &manager).await, state);
            assert_eq!(audited(&store).await[1].outcome.slug(), "failed");
        }
    }

    #[tokio::test]
    async fn without_the_grant_the_list_is_read_and_the_ask_refused() {
        let (service, manager, store) = lab(Ok(Asked::Found));
        let viewer = who(Role::Viewer);
        let listing = service
            .subtitles_of(&viewer, None, &selection().work)
            .await
            .unwrap();
        assert!(listing.sources[0].subtitled.known);
        assert_eq!(listing.sources[0].subtitled.missing, [language("pt")]);
        assert!(!listing.sources[0].can_ask);
        let refused = service
            .ask_subtitle(&viewer, None, "subs", &selection())
            .await;
        assert!(matches!(refused, Err(RequestError::Forbidden)));
        assert_eq!(audited(&store).await[0].outcome.slug(), "refused");
        assert_eq!(manager.searches.load(Ordering::SeqCst), 0);
        assert!(asks(&service).await.is_empty());

        // Nor may a member without a view read at all.
        let member = service
            .subtitles_of(&who(Role::Member), None, &selection().work)
            .await;
        assert!(matches!(member, Err(ProviderError::Unauthorized(_))));
    }

    #[tokio::test]
    async fn what_does_not_name_one_subtitle_is_refused() {
        let (service, manager, store) = lab(Ok(Asked::Found));
        let operator = who(Role::Operator);
        let change = |change: &dyn Fn(&mut Selection)| {
            let mut selection = selection();
            change(&mut selection);
            selection
        };
        let invalid = [
            change(&|s| s.confirm = false),
            change(&|s| s.language = "p".into()),
            change(&|s| s.language = "p1".into()),
            change(&|s| s.language = "portuguese".into()),
            change(&|s| s.work.tvdb = None),
            change(&|s| s.work.season = None),
            change(&|s| s.work.imdb = Some("a\nb".into())),
        ];
        for selection in &invalid {
            let answer = service
                .ask_subtitle(&operator, None, "subs", selection)
                .await;
            assert!(matches!(answer, Err(RequestError::Invalid)));
        }
        let unknown = service
            .ask_subtitle(&operator, None, "other", &selection())
            .await;
        assert!(matches!(unknown, Err(RequestError::Missing)));
        let events = audited(&store).await;
        assert_eq!(events.len(), invalid.len() + 1);
        assert!(events
            .iter()
            .all(|event| event.outcome.slug() == "refused" && !event.target.contains('\n')));
        assert_eq!(manager.searches.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn a_flood_is_held_back_and_nothing_is_asked_without_an_audit_log() {
        let (service, _, store) = lab(Ok(Asked::Found));
        let service = service.with_action_limit(ActionLimit {
            burst: 1,
            window: Duration::from_secs(60),
        });
        let viewer = who(Role::Viewer);
        for _ in 0..4 {
            let _ = service
                .ask_subtitle(&viewer, None, "subs", &selection())
                .await;
        }
        let over = service
            .ask_subtitle(&viewer, None, "subs", &selection())
            .await;
        assert!(matches!(
            over,
            Err(RequestError::Action(ActionError::TooMany { .. }))
        ));
        assert_eq!(audited(&store).await.len(), 2);

        let bare = Service::new(Providers::default(), Vec::new(), Duration::from_millis(50));
        let answer = bare
            .ask_subtitle(&who(Role::Operator), None, "subs", &selection())
            .await;
        assert!(matches!(
            answer,
            Err(RequestError::Action(ActionError::NotAudited(_)))
        ));
    }

    #[test]
    fn what_was_asked_is_kept_an_hour_and_at_most_so_many() {
        let asks = Arc::new(Asks::default());
        let now = Instant::now();
        let work = |tvdb| Work {
            tvdb: Some(tvdb),
            ..selection().work
        };
        let mut places = Vec::new();
        for tvdb in 1..=KEPT_MAX as u64 {
            match asks.begin("subs", &work(tvdb), "pt", now) {
                Begin::Started(place) => places.push(place),
                _ => panic!("there is room"),
            }
        }
        assert!(matches!(
            asks.begin("subs", &work(999), "pt", now),
            Begin::Full
        ));
        // One that ended gives its place; one dropped leaves none behind.
        places.remove(0).end(Asked::NotFound);
        assert_eq!(asks.of("subs", &work(1), now)[0].state, Asked::NotFound);
        drop(asks.begin("subs", &work(999), "pt", now));
        assert!(asks.of("subs", &work(1), now).is_empty());
        assert!(asks.of("subs", &work(999), now).is_empty());
        assert_eq!(asks.of("subs", &work(2), now).len(), 1);
        assert!(asks.of("other", &work(2), now).is_empty());
        assert!(asks.of("subs", &work(2), now + KEPT_FOR).is_empty());
    }
}
