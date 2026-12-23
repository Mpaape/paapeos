//! Seasons chosen, a request taken back by whom it belongs to, and the
//! subtitle that is searched for once a title arrived.

use super::*;
use crate::audit::stamped;
use paapeos_core::async_trait;
use paapeos_core::media_requests::{
    Asked as Made, Availability, Kind, Season, Selection, WantedTitle,
};
use paapeos_core::media_subtitles::{Asked, Language};
use paapeos_core::model::{AuditEvent, Requests, Subtitles};
use paapeos_core::ports::{AuditLog, Providers, SubtitleProvider};
use paapeos_store::MemoryStore;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

/// A request manager with a series, whose first season the house has, and a
/// film.
#[derive(Default)]
struct Manager {
    /// It was written before these routes.
    older: bool,
    /// It does not say how many episodes a season has.
    uncounted: bool,
    made: AtomicU64,
    /// What reached it, and what it follows.
    asked: Mutex<Vec<(u64, Option<Vec<u32>>)>>,
    tracked: Mutex<Vec<Tracked>>,
}

impl Manager {
    fn arrives(&self, request: &str, state: Progress) {
        let mut tracked = self.tracked.lock().unwrap();
        let found = tracked.iter_mut().find(|one| one.id == request);
        found.unwrap().state = state;
    }
}

#[async_trait]
impl RequestProvider for Manager {
    fn name(&self) -> String {
        "Requests".into()
    }
    fn request_id(&self) -> Option<&str> {
        Some("asks")
    }
    async fn requests(&self) -> ProviderResult<Requests> {
        unreachable!()
    }
    async fn request_title_as(
        &self,
        kind: Kind,
        id: u64,
        seasons: Option<&[u32]>,
    ) -> ProviderResult<Made> {
        let seasons = seasons.map(<[u32]>::to_vec);
        self.asked.lock().unwrap().push((id, seasons.clone()));
        let request = (self.made.fetch_add(1, Ordering::SeqCst) + 1).to_string();
        self.tracked.lock().unwrap().push(Tracked {
            id: request.clone(),
            kind,
            title: "A Title".into(),
            year: "2026".into(),
            tmdb: Some(id),
            tvdb: (kind == Kind::Tv).then_some(12345),
            state: Progress::Approved,
            asked_by: None,
            asked_at: None,
            poster: false,
            seasons: seasons.unwrap_or_default(),
            date: Some("2027-01-14".into()),
        });
        Ok(Made {
            state: Availability::Requested,
            request: Some(request),
        })
    }
    fn tells_titles(&self) -> bool {
        !self.older
    }
    async fn wanted_title(&self, kind: Kind, id: u64) -> ProviderResult<WantedTitle> {
        if self.older {
            return Err(ProviderError::Unsupported("older".into()));
        }
        let season = |number, state| Season {
            number,
            episodes: (!self.uncounted).then_some(2),
            date: None,
            state,
        };
        let series = kind == Kind::Tv;
        Ok(WantedTitle {
            id,
            kind,
            title: "A Title".into(),
            year: "2026".into(),
            summary: String::new(),
            state: Availability::Partial,
            tvdb: series.then_some(12345),
            imdb: Some("tt0000007".into()),
            date: Some("2027-01-14".into()),
            seasons: if series {
                vec![
                    season(1, Availability::Available),
                    season(2, Availability::Missing),
                    season(3, Availability::Missing),
                    season(4, Availability::Missing),
                ]
            } else {
                Vec::new()
            },
            poster: false,
            picture: None,
        })
    }
    fn withdraws(&self) -> bool {
        !self.older
    }
    async fn withdraw(&self, request: &str) -> ProviderResult<Withdrawn> {
        let mut tracked = self.tracked.lock().unwrap();
        let at = tracked
            .iter()
            .position(|one| one.id == request)
            .ok_or_else(|| ProviderError::NotFound("no such request".into()))?;
        if !tracked[at].state.is_open() {
            return Ok(Withdrawn::Finished);
        }
        tracked.remove(at);
        Ok(Withdrawn::Done)
    }
    async fn tracked(&self) -> ProviderResult<Vec<Tracked>> {
        Ok(self.tracked.lock().unwrap().clone())
    }
}

/// A subtitle manager that offers Portuguese and Spanish.
struct Finder {
    /// It knows the title.
    known: Mutex<bool>,
    /// Every title comes with a Portuguese subtitle.
    there: bool,
    end: ProviderResult<Asked>,
    searches: Mutex<Vec<String>>,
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
impl SubtitleProvider for Finder {
    fn name(&self) -> String {
        "Subtitles".into()
    }
    async fn subtitles(&self) -> ProviderResult<Subtitles> {
        unreachable!()
    }
    fn subtitle_id(&self) -> Option<&str> {
        Some("subs")
    }
    async fn languages(&self) -> ProviderResult<Vec<Language>> {
        Ok(vec![language("pt"), language("es")])
    }
    async fn subtitles_of(&self, _: &Work) -> ProviderResult<Subtitled> {
        Ok(Subtitled {
            known: *self.known.lock().unwrap(),
            has: self.there.then(|| language("pt")).into_iter().collect(),
            missing: Vec::new(),
        })
    }
    async fn ask_subtitle(&self, work: &Work, language: &str) -> ProviderResult<Asked> {
        let name = match (work.season, work.episode) {
            (Some(season), Some(episode)) => format!("s{season}e{episode} {language}"),
            _ => format!("film {language}"),
        };
        self.searches.lock().unwrap().push(name);
        self.end.clone()
    }
}

struct House {
    service: Arc<Service>,
    manager: Arc<Manager>,
    finder: Arc<Finder>,
    store: Arc<MemoryStore>,
}

fn house_of(manager: Manager, there: bool, end: ProviderResult<Asked>) -> House {
    let manager = Arc::new(manager);
    let finder = Arc::new(Finder {
        known: Mutex::new(true),
        there,
        end,
        searches: Mutex::default(),
    });
    let store = Arc::new(MemoryStore::default());
    let providers = Providers {
        requests: vec![Sourced::new(
            "asks",
            manager.clone() as Arc<dyn RequestProvider>,
        )],
        subtitles: vec![Sourced::new(
            "subs",
            finder.clone() as Arc<dyn SubtitleProvider>,
        )],
        ..Providers::default()
    };
    let rules =
        "[services.asks]\npeople = { ana = \"operate\", rui = \"operate\", op = \"operate\" }\n\
                 [services.subs]\npeople = { ana = \"operate\" }\n";
    let service = Service::new(providers, Vec::new(), Duration::from_millis(500))
        .with_audit(stamped(store.clone()))
        .with_state(store.clone())
        .with_access(toml::from_str(rules).unwrap());
    House {
        service: Arc::new(service),
        manager,
        finder,
        store,
    }
}

fn house() -> House {
    house_of(Manager::default(), false, Ok(Asked::Found))
}

fn person(name: &str) -> Principal {
    let role = match name {
        "op" => Role::Operator,
        _ => Role::Member,
    };
    Principal {
        name: name.into(),
        role,
    }
}

fn series(seasons: &[u32]) -> Selection {
    Selection {
        id: 7,
        kind: Kind::Tv,
        confirm: true,
        seasons: Some(seasons.to_vec()),
        ..Selection::default()
    }
}

fn film() -> Selection {
    Selection {
        id: 9,
        confirm: true,
        ..Selection::default()
    }
}

fn with(mut selection: Selection, language: &str) -> Selection {
    selection.subtitle = Some(language.into());
    selection
}

impl House {
    fn view(&self, who: &Principal) -> Service {
        let visible = self.service.visible_to(&Subject::person(who));
        self.service.viewed(&visible)
    }

    async fn ask(&self, name: &str, selection: &Selection) -> Result<String, RequestError> {
        let who = person(name);
        let asked = self
            .view(&who)
            .request_media(&who, None, "asks", selection)
            .await?;
        Ok(asked.request.unwrap())
    }

    async fn cancel(&self, name: &str, request: &str) -> Result<(), RequestError> {
        let who = person(name);
        let (source, request) = request.split_once('/').unwrap();
        self.view(&who)
            .cancel_media_request(&who, source, request, true)
            .await
    }

    async fn followed(&self, name: &str) -> Vec<Followed> {
        let who = person(name);
        let following = self.view(&who).media_requests_followed(&who, None).await;
        following.unwrap().items
    }

    async fn subtitle(&self) -> SubtitleState {
        let items = self.followed("ana").await;
        items[0].subtitle.clone().unwrap().state
    }

    /// Lets the server look for what arrived, until nothing changes.
    async fn looks(&self, now: u64) {
        for _ in 0..12 {
            self.service.media_arrivals(now).await;
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    fn searches(&self) -> Vec<String> {
        self.finder.searches.lock().unwrap().clone()
    }

    async fn audited(&self, action: &str) -> Vec<AuditEvent> {
        let mut events = self.store.recent(100).await.unwrap();
        events.retain(|event| event.action == action);
        events.reverse();
        events
    }
}

#[tokio::test]
async fn only_the_seasons_chosen_reach_the_manager() {
    let house = house();
    house.ask("ana", &series(&[2, 4])).await.unwrap();
    assert_eq!(
        *house.manager.asked.lock().unwrap(),
        [(7, Some(vec![2, 4]))]
    );
    let followed = &house.followed("ana").await[0];
    assert_eq!(followed.seasons, [2, 4]);
    assert_eq!(followed.date.as_deref(), Some("2027-01-14"));
    let events = house.audited("media.request").await;
    assert_eq!(events[0].target, "asks Tv 7 s2,s4");

    let refused = [
        series(&[]),
        series(&[2, 2]),
        series(&(1..=101).collect::<Vec<_>>()),
        Selection {
            seasons: Some(vec![1]),
            ..film()
        },
    ];
    for selection in &refused {
        let answer = house.ask("ana", selection).await;
        assert!(matches!(answer, Err(RequestError::Invalid)));
    }
    assert_eq!(house.manager.asked.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_title_says_its_seasons_and_the_languages_the_reader_may_ask_in() {
    let house = house();
    let read = async |name: &str| {
        let who = person(name);
        let view = house.view(&who);
        view.media_askable(&who, None, "asks", "tv-7").await
    };
    let ana = read("ana").await.unwrap();
    let missing = ana.title.seasons.iter();
    let missing = missing.filter(|season| season.state == Availability::Missing);
    assert_eq!(missing.count(), 3);
    assert!(ana.can_request);
    let codes: Vec<&str> = ana.subtitles.iter().map(|one| one.code.as_str()).collect();
    assert_eq!(codes, ["pt", "es"]);
    // One the subtitle manager is not open to is offered none, and gets none.
    assert!(read("rui").await.unwrap().subtitles.is_empty());
    let refused = house.ask("rui", &with(film(), "pt")).await;
    assert!(matches!(refused, Err(RequestError::Language)));
    let refused = house.ask("ana", &with(film(), "fr")).await;
    assert!(matches!(refused, Err(RequestError::Language)));
    assert!(house.manager.asked.lock().unwrap().is_empty());
    // Somebody no rule lets in learns of no title.
    assert!(read("eva").await.is_err());
    let who = person("ana");
    for item in ["tv-0", "tv-x", "book-7", "../7"] {
        let view = house.view(&who);
        let answer = view.media_askable(&who, None, "asks", item).await;
        assert!(matches!(answer, Err(ProviderError::NotFound(_))));
    }
}

#[tokio::test]
async fn a_request_is_taken_back_by_who_asked_or_by_an_operator_alone() {
    let house = house();
    let first = house.ask("ana", &film()).await.unwrap();
    let can = async |name: &str| house.followed(name).await[0].can_cancel;
    assert_eq!(
        (can("ana").await, can("rui").await, can("op").await),
        (true, false, true)
    );

    // Another person's request answers as one that is not there.
    for (name, request) in [("rui", first.as_str()), ("ana", "asks/99"), ("ana", "x/1")] {
        let answer = house.cancel(name, request).await;
        assert!(matches!(answer, Err(RequestError::Missing)), "{name}");
    }
    let refusals = house.audited(CANCEL_AUDIT).await;
    assert_eq!(refusals.len(), 3);
    assert_eq!(refusals[0].outcome, refusals[1].outcome);
    assert_eq!(house.manager.tracked.lock().unwrap().len(), 1);

    house.cancel("ana", &first).await.unwrap();
    assert!(house.followed("ana").await.is_empty());
    let outcomes: Vec<&str> = house.audited(CANCEL_AUDIT).await[3..]
        .iter()
        .map(|event| event.outcome.slug())
        .collect();
    assert_eq!(outcomes, ["requested", "succeeded"]);
    assert!(house.store.keys(ASKED).await.unwrap().is_empty());

    let second = house.ask("ana", &film()).await.unwrap();
    house.cancel("op", &second).await.unwrap();
    assert!(house.followed("op").await.is_empty());

    // Once a part of it arrived it is over, for everybody.
    let third = house.ask("ana", &film()).await.unwrap();
    let (_, id) = third.split_once('/').unwrap();
    house.manager.arrives(id, Progress::Partial);
    assert!(!can("ana").await && !can("op").await);
    for name in ["ana", "op"] {
        let answer = house.cancel(name, &third).await;
        assert!(matches!(answer, Err(RequestError::Finished)), "{name}");
    }
    assert_eq!(house.followed("ana").await.len(), 1);
}

#[tokio::test]
async fn who_may_only_look_at_the_manager_now_takes_nothing_back() {
    let mut house = house();
    let request = house.ask("ana", &film()).await.unwrap();
    let rules = "[services.asks]\npeople = { ana = \"read\" }\n";
    let providers = Providers {
        requests: house.service.providers.requests.clone(),
        ..Providers::default()
    };
    let service = Service::new(providers, Vec::new(), Duration::from_millis(500))
        .with_audit(stamped(house.store.clone()))
        .with_state(house.store.clone())
        .with_access(toml::from_str(rules).unwrap());
    house.service = Arc::new(service);
    assert!(!house.followed("ana").await[0].can_cancel);
    let answer = house.cancel("ana", &request).await;
    assert!(matches!(answer, Err(RequestError::Missing)));
    assert_eq!(house.manager.tracked.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_request_nobody_is_known_to_have_made_is_an_operators() {
    let house = house();
    house
        .manager
        .request_title_as(Kind::Movie, 9, None)
        .await
        .unwrap();
    assert!(!house.followed("ana").await[0].can_cancel);
    let answer = house.cancel("ana", "asks/1").await;
    assert!(matches!(answer, Err(RequestError::Missing)));
    assert!(house.followed("op").await[0].can_cancel);
    house.cancel("op", "asks/1").await.unwrap();
}

#[tokio::test]
async fn an_older_manager_is_offered_none_of_it() {
    let older = Manager {
        older: true,
        ..Manager::default()
    };
    let house = house_of(older, false, Ok(Asked::Found));
    let request = house.ask("op", &film()).await.unwrap();
    assert!(!house.followed("op").await[0].can_cancel);
    let answer = house.cancel("op", &request).await;
    assert!(answer.is_err());
    let who = person("op");
    let view = house.view(&who);
    let title = view.media_askable(&who, None, "asks", "tv-7").await;
    assert!(matches!(title, Err(ProviderError::Unsupported(_))));
    let found = house.service.providers.requests[0].tells_titles();
    assert!(!found);
}

#[tokio::test]
async fn the_subtitle_is_searched_for_once_when_the_title_arrives() {
    let house = house();
    house.ask("ana", &with(film(), "pt")).await.unwrap();
    house.looks(1).await;
    assert_eq!(house.subtitle().await, SubtitleState::Waiting);
    assert!(house.searches().is_empty());

    // It is here, and the subtitle manager does not know it yet.
    house.manager.arrives("1", Progress::Available);
    *house.finder.known.lock().unwrap() = false;
    house.looks(2).await;
    assert_eq!(house.subtitle().await, SubtitleState::Waiting);
    assert!(house.searches().is_empty());

    *house.finder.known.lock().unwrap() = true;
    house.looks(60).await;
    assert_eq!(house.subtitle().await, SubtitleState::Found);
    assert_eq!(house.searches(), ["film pt"]);
    // Asked as the person who wanted it.
    let events = house.audited(crate::media_subtitles::SUBTITLE_AUDIT).await;
    assert!(events.iter().all(|event| event.actor == "ana"));
    house.looks(120).await;
    assert_eq!(house.searches().len(), 1);
}

#[tokio::test]
async fn a_title_that_comes_with_the_subtitle_starts_no_search() {
    let house = house_of(Manager::default(), true, Ok(Asked::Found));
    house.ask("ana", &with(film(), "pt")).await.unwrap();
    house.manager.arrives("1", Progress::Available);
    house.looks(1).await;
    assert_eq!(house.subtitle().await, SubtitleState::Found);
    assert!(house.searches().is_empty());
}

#[tokio::test]
async fn each_episode_of_the_seasons_asked_for_is_searched_for() {
    let house = house_of(Manager::default(), false, Ok(Asked::NotFound));
    house
        .ask("ana", &with(series(&[2, 4]), "es"))
        .await
        .unwrap();
    house.manager.arrives("1", Progress::Available);
    house.looks(1).await;
    assert_eq!(
        house.searches(),
        ["s2e1 es", "s2e2 es", "s4e1 es", "s4e2 es"]
    );
    assert_eq!(house.subtitle().await, SubtitleState::NotFound);
}

#[tokio::test]
async fn a_subtitle_nothing_was_looked_for_is_not_said_to_be_there() {
    let uncounted = Manager {
        uncounted: true,
        ..Manager::default()
    };
    let house = house_of(uncounted, false, Ok(Asked::Found));
    house.ask("ana", &with(series(&[2]), "pt")).await.unwrap();
    house.manager.arrives("1", Progress::Available);
    house.looks(1).await;
    assert!(house.searches().is_empty());
    assert_eq!(house.subtitle().await, SubtitleState::Failed);
}

#[tokio::test]
async fn a_search_that_fails_is_said_in_the_request_and_leaves_it_alone() {
    let broken = Err(ProviderError::Unreachable("no route".into()));
    let house = house_of(Manager::default(), false, broken);
    house.ask("ana", &with(film(), "pt")).await.unwrap();
    house.manager.arrives("1", Progress::Available);
    house.looks(1).await;
    assert_eq!(house.subtitle().await, SubtitleState::Failed);
    assert_eq!(house.followed("ana").await[0].state, Progress::Available);
    // One the subtitle manager never hears of is given up in the end.
    house.ask("ana", &with(film(), "pt")).await.unwrap();
    house.manager.arrives("2", Progress::Available);
    *house.finder.known.lock().unwrap() = false;
    house.looks(1).await;
    house.looks(1 + PATIENCE_SECS).await;
    assert!(house
        .followed("ana")
        .await
        .iter()
        .all(|item| item.subtitle.as_ref().unwrap().state == SubtitleState::Failed));
    assert_eq!(house.searches().len(), 1);
}
