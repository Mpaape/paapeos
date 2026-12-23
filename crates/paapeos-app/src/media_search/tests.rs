//! The one search, with stand-ins for a media server and a request manager.

use crate::Service;
use paapeos_core::access::Subject;
use paapeos_core::async_trait;
use paapeos_core::media_catalog::{Title, TitleIds, TitleKind};
use paapeos_core::media_requests::{Availability, Everywhere, Kind, Match, Open};
use paapeos_core::model::{Library, Playback, Principal, Requests, Role};
use paapeos_core::ports::{
    MediaProvider, ProviderError, ProviderResult, Providers, RequestProvider, Sourced,
};
use std::sync::Arc;
use std::time::Duration;

/// How a stand-in media server answers a search.
#[derive(Clone, Copy)]
enum Searches {
    Finds,
    Cannot,
    Fails,
}

/// A media server that holds the film with TMDB id 603 and the series with
/// TVDB id 121361.
struct Server(&'static str, Searches);

fn title(id: &str, kind: TitleKind, tmdb: Option<u64>, tvdb: Option<u64>) -> Title {
    Title {
        id: id.into(),
        kind,
        title: "A Title".into(),
        library: None,
        year: None,
        summary: None,
        minutes: None,
        series: None,
        series_id: None,
        season: None,
        episode: None,
        children: None,
        unwatched: None,
        watched: None,
        position_secs: None,
        added: None,
        ids: TitleIds {
            tmdb,
            tvdb,
            imdb: None,
        },
        pictures: Vec::new(),
    }
}

#[async_trait]
impl MediaProvider for Server {
    fn name(&self) -> String {
        format!("Server {}", self.0)
    }
    async fn libraries(&self) -> ProviderResult<Vec<Library>> {
        unreachable!()
    }
    async fn playing(&self) -> ProviderResult<Vec<Playback>> {
        unreachable!()
    }
    fn catalog_id(&self) -> Option<&str> {
        Some(self.0)
    }
    async fn catalog_search(&self, query: &str, limit: usize) -> ProviderResult<Vec<Title>> {
        assert_eq!((query, limit), ("A Title", 20));
        match self.1 {
            Searches::Finds => Ok(vec![
                title("10", TitleKind::Film, Some(603), None),
                title("20", TitleKind::Series, Some(1399), Some(121_361)),
            ]),
            Searches::Cannot => Err(ProviderError::Unsupported("no search".into())),
            Searches::Fails => Err(ProviderError::Unreachable("no route".into())),
        }
    }
    async fn catalog_find(
        &self,
        _title: &str,
        tmdb: Option<u64>,
        tvdb: Option<u64>,
    ) -> ProviderResult<Option<String>> {
        Ok(match (tmdb, tvdb) {
            (Some(603), None) => Some("10".into()),
            (None, Some(121_361)) => Some("20".into()),
            // Known to the server and not found by its name.
            (Some(550), None) => Some("30".into()),
            _ => None,
        })
    }
}

fn found(id: u64, kind: Kind, tvdb: Option<u64>, state: Availability) -> Match {
    Match {
        id,
        kind,
        title: "A Title".into(),
        year: String::new(),
        summary: String::new(),
        state,
        tmdb: Some(id),
        tvdb,
        open: None,
        poster: id != 604,
        picture: None,
    }
}

struct Manager;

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
    async fn search_titles(&self, _query: &str) -> ProviderResult<Vec<Match>> {
        Ok(vec![
            // The house lists these two.
            found(603, Kind::Movie, None, Availability::Available),
            found(1399, Kind::Tv, Some(121_361), Availability::Partial),
            // Available, and the house does not list it for this name.
            found(550, Kind::Movie, None, Availability::Available),
            // A look-alike with another id, available or not.
            found(604, Kind::Movie, None, Availability::Available),
            // A series with the film's number is another work, and is not in
            // the library yet.
            found(603, Kind::Tv, None, Availability::Missing),
        ])
    }
}

fn who(role: Role) -> Principal {
    Principal {
        name: "sam".into(),
        role,
    }
}

fn service(servers: &[(&'static str, Searches)], manager: bool) -> Service {
    let providers = Providers {
        media: servers
            .iter()
            .map(|(id, searches)| {
                Sourced::new(
                    *id,
                    Arc::new(Server(id, *searches)) as Arc<dyn MediaProvider>,
                )
            })
            .collect(),
        requests: manager
            .then(|| Sourced::new("asks", Arc::new(Manager) as Arc<dyn RequestProvider>))
            .into_iter()
            .collect(),
        ..Providers::default()
    };
    Service::new(providers, Vec::new(), Duration::from_millis(200))
}

async fn search(service: &Service) -> Everywhere {
    service
        .media_search(&who(Role::Viewer), None, " A Title ")
        .await
        .unwrap()
}

fn sources(found: &Everywhere) -> Vec<(&str, usize, Option<&str>)> {
    found
        .house
        .iter()
        .map(|held| {
            (
                held.source.as_str(),
                held.items.len(),
                held.error.as_deref(),
            )
        })
        .collect()
}

#[tokio::test]
async fn a_house_without_a_request_manager_searches_its_own_library() {
    let found = search(&service(&[("films", Searches::Finds)], false)).await;
    assert_eq!(sources(&found), [("films", 2, None)]);
    assert_eq!(found.house[0].name, "Server films");
    assert!(found.ask.sources.is_empty() && !found.ask.can_request);
}

#[tokio::test]
async fn a_title_the_house_has_appears_once_and_only_its_own_id_opens_one() {
    let found = search(&service(&[("films", Searches::Finds)], true)).await;
    let asks: Vec<_> = found.ask.sources[0]
        .items
        .iter()
        .map(|one| (one.kind, one.id, one.open.clone()))
        .collect();
    let open = |item: &str| {
        Some(Open {
            source: "films".into(),
            item: item.into(),
        })
    };
    assert_eq!(
        asks,
        [
            (Kind::Movie, 550, open("30")),
            (Kind::Movie, 604, None),
            (Kind::Tv, 603, None),
        ]
    );
    // The search of the request managers alone says what opens a title too.
    let alone = service(&[("films", Searches::Finds)], true)
        .search_media_requests(&who(Role::Viewer), None, "A Title")
        .await
        .unwrap();
    let opens: Vec<_> = alone.sources[0]
        .items
        .iter()
        .map(|one| one.open.clone())
        .collect();
    assert_eq!(opens, [open("10"), open("20"), open("30"), None, None]);
}

#[tokio::test]
async fn a_source_that_does_not_search_or_fails_leaves_the_others() {
    let found = search(&service(
        &[
            ("quiet", Searches::Cannot),
            ("down", Searches::Fails),
            ("films", Searches::Finds),
        ],
        false,
    ))
    .await;
    assert_eq!(
        sources(&found),
        [("down", 0, Some("search unavailable")), ("films", 2, None)]
    );
}

#[tokio::test]
async fn a_member_searches_only_the_sources_in_their_view() {
    let lab = Arc::new(
        service(
            &[("films", Searches::Finds), ("other", Searches::Finds)],
            true,
        )
        .with_access(toml::from_str("[services.films]\npeople = { sam = \"read\" }\n").unwrap()),
    );
    let sam = who(Role::Member);
    // Outside a view cut for them a member searches nothing.
    assert!(matches!(
        lab.media_search(&sam, None, "A Title").await,
        Err(ProviderError::Unauthorized(_))
    ));
    let view = Arc::new(lab.viewed(&lab.visible_to(&Subject::person(&sam))));
    let found = view.media_search(&sam, None, "A Title").await.unwrap();
    assert_eq!(sources(&found), [("films", 2, None)]);
    assert!(found.ask.sources.is_empty());
}

#[tokio::test]
async fn the_text_is_short_and_says_something() {
    let service = service(&[("films", Searches::Finds)], false);
    for text in [" ", "a\nb", &"a".repeat(121)] {
        assert!(matches!(
            service.media_search(&who(Role::Viewer), None, text).await,
            Err(ProviderError::Invalid(_))
        ));
    }
}
