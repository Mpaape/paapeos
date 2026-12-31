//! Who gets the picture of a title the house does not have.

use super::*;
use paapeos_core::access::Subject;
use paapeos_core::async_trait;
use paapeos_core::media_requests::{Availability, Kind, Match, Progress};
use paapeos_core::model::Requests;
use paapeos_core::ports::{Providers, Sourced};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

/// A request manager with a request for film 603, whose search finds the film
/// its text numbers.
#[derive(Default)]
struct Manager {
    /// Whether it does not say what was asked of it.
    down: bool,
    listed: AtomicUsize,
    pictures: AtomicUsize,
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
    async fn search_titles(&self, query: &str) -> ProviderResult<Vec<Match>> {
        let id = query.parse().unwrap();
        Ok(vec![Match {
            id,
            kind: Kind::Movie,
            title: "A Film".into(),
            year: String::new(),
            summary: String::new(),
            state: Availability::Missing,
            tmdb: Some(id),
            tvdb: None,
            open: None,
            poster: id != 700,
            picture: None,
        }])
    }
    async fn tracked(&self) -> ProviderResult<Vec<Tracked>> {
        self.listed.fetch_add(1, Ordering::SeqCst);
        if self.down {
            return Err(ProviderError::Unreachable("no route".into()));
        }
        Ok(vec![Tracked {
            id: "42".into(),
            kind: Kind::Movie,
            title: "An Asked Film".into(),
            year: String::new(),
            tmdb: Some(603),
            tvdb: None,
            state: Progress::Asked,
            asked_by: None,
            asked_at: None,
            poster: true,
            seasons: Vec::new(),
            date: None,
        }])
    }
    async fn wanted_picture(
        &self,
        kind: Kind,
        id: u64,
        _picture: PictureKind,
        _width: u32,
    ) -> ProviderResult<Picture> {
        assert_eq!(kind, Kind::Movie);
        self.pictures.fetch_add(1, Ordering::SeqCst);
        if id == 800 {
            return Err(ProviderError::Unsupported("no proxy".into()));
        }
        Ok(Picture {
            content_type: "image/jpeg".into(),
            bytes: id.to_string().into_bytes(),
        })
    }
}

fn service(manager: &Arc<Manager>) -> Service {
    let manager = manager.clone() as Arc<dyn RequestProvider>;
    let providers = Providers {
        requests: vec![Sourced::new("asks", manager)],
        ..Providers::default()
    };
    Service::new(providers, Vec::new(), Duration::from_millis(200))
}

fn who(name: &str, role: Role) -> Principal {
    Principal {
        name: name.into(),
        role,
    }
}

fn asker(name: &str, role: Role) -> Asker {
    Asker::person(who(name, role))
}

async fn search(service: &Service, asker: &Asker, id: u64) -> Option<String> {
    let who = asker.principal().unwrap();
    let mut found = service
        .search_media_requests(who, None, &id.to_string())
        .await
        .unwrap();
    found.sources[0].items.remove(0).picture
}

async fn poster(service: &Service, asker: &Asker, item: &str) -> ProviderResult<Picture> {
    service
        .wanted_picture(asker, "asks", item, PictureKind::Poster, 320)
        .await
}

fn not_found(answer: &ProviderResult<Picture>) -> bool {
    *answer == Err(no_picture())
}

#[tokio::test]
async fn a_result_opens_its_picture_for_whom_it_was_shown_to_and_nobody_else() {
    let manager = Arc::new(Manager::default());
    let service = service(&manager);
    let (ana, rui) = (asker("ana", Role::Viewer), asker("rui", Role::Viewer));
    assert!(not_found(&poster(&service, &ana, "movie-550").await));

    let address = search(&service, &ana, 550).await;
    assert_eq!(
        address.as_deref(),
        Some("/api/v1/media/requests/asks/picture/movie-550?kind=poster&width=320")
    );
    assert_eq!(search(&service, &ana, 700).await, None, "it has none");
    let picture = poster(&service, &ana, "movie-550").await.unwrap();
    assert_eq!(picture.bytes, b"550");
    assert!(poster(&service, &ana, "movie-550").await.is_ok());
    assert_eq!(manager.pictures.load(Ordering::SeqCst), 1, "kept");

    // It is in the cache, and still not there for who did not search it, nor
    // under the same name with another role.
    for other in [&rui, &asker("ana", Role::Operator)] {
        assert!(not_found(&poster(&service, other, "movie-550").await));
    }
    // A series with the film's number, and what is no title at all.
    for item in ["tv-550", "550", "movie-0550", "movie-550/../551", ""] {
        assert!(not_found(&poster(&service, &ana, item).await), "{item}");
    }
    assert_eq!(manager.pictures.load(Ordering::SeqCst), 1);
    assert_eq!(manager.listed.load(Ordering::SeqCst), 1, "read once");
}

#[tokio::test]
async fn a_request_opens_its_picture_for_whoever_may_read_it() {
    let manager = Arc::new(Manager::default());
    let service = service(&manager);
    let ana = asker("ana", Role::Viewer);
    // Nobody looked at the list yet: it is read for the picture.
    let picture = poster(&service, &ana, "movie-603").await.unwrap();
    assert_eq!(picture.bytes, b"603");
    let followed = service
        .media_requests_followed(ana.principal().unwrap(), None)
        .await
        .unwrap();
    assert_eq!(
        followed.items[0].picture.as_deref(),
        Some("/api/v1/media/requests/asks/picture/movie-603?kind=poster&width=320")
    );

    let nobody = Asker {
        principal: None,
        ..ana.clone()
    };
    assert!(matches!(
        poster(&service, &nobody, "movie-603").await,
        Err(ProviderError::Unauthorized(_))
    ));
    let elsewhere = service.wanted_picture(&ana, "other", "movie-603", PictureKind::Poster, 320);
    assert!(not_found(&elsewhere.await));
    let odd = service.wanted_picture(&ana, "asks", "movie-603", PictureKind::Poster, 321);
    assert!(matches!(odd.await, Err(ProviderError::Unsupported(_))));
}

#[tokio::test]
async fn a_member_reads_it_only_from_a_source_a_rule_grants_them() {
    let manager = Arc::new(Manager::default());
    let rules = "[services.asks]\npeople = { ana = \"read\" }\n";
    let service = Arc::new(service(&manager).with_access(toml::from_str(rules).unwrap()));
    for (name, granted) in [("ana", true), ("rui", false)] {
        let member = who(name, Role::Member);
        let view = Arc::new(service.viewed(&service.visible_to(&Subject::person(&member))));
        let answer = poster(&view, &Asker::person(member), "movie-603").await;
        assert_eq!(answer.is_ok(), granted, "{name}: {answer:?}");
        assert!(granted || not_found(&answer));
    }
}

#[tokio::test]
async fn the_group_has_what_may_be_seen_and_calls_the_rest_missing() {
    let manager = Arc::new(Manager::default());
    let service = service(&manager);
    let ana = asker("ana", Role::Viewer);
    for id in [550, 800] {
        search(&service, &ana, id).await;
    }
    let items = ["movie-550", "movie-551", "movie-603", "movie-800", "x"].map(str::to_owned);
    let ask = |source: &'static str| {
        service.media_pictures(&ana, source, &items, PictureKind::Poster, 320)
    };
    let group = ask("asks").await.unwrap();
    let there: Vec<_> = group.pictures.iter().map(|(item, _)| item).collect();
    assert_eq!(there, ["movie-550", "movie-603"]);
    // Without the image proxy (800) the page keeps its own tile.
    assert_eq!(group.missing, ["movie-551", "movie-800", "x"]);
    let unknown = ask("other").await;
    assert!(matches!(unknown, Err(ProviderError::NotFound(_))));
}

#[tokio::test]
async fn a_manager_that_does_not_list_its_requests_still_serves_what_was_shown() {
    let manager = Arc::new(Manager {
        down: true,
        ..Manager::default()
    });
    let service = service(&manager);
    let ana = asker("ana", Role::Viewer);
    search(&service, &ana, 550).await;
    let items = ["movie-550", "movie-603"].map(str::to_owned);
    let group = service
        .media_pictures(&ana, "asks", &items, PictureKind::Poster, 320)
        .await
        .unwrap();
    assert_eq!(group.pictures.len(), 1);
    assert!(group.missing.is_empty(), "603 is to be asked again");
}

#[tokio::test]
async fn a_manager_that_serves_no_pictures_is_known_until_it_serves_one() {
    let manager = Arc::new(Manager::default());
    let service = service(&manager);
    let ana = asker("ana", Role::Viewer);
    for id in [550, 800] {
        search(&service, &ana, id).await;
    }
    assert!(!service.pictures.refused_by("asks"), "nobody asked it");
    let refused = poster(&service, &ana, "movie-800").await;
    assert!(matches!(refused, Err(ProviderError::Unsupported(_))));
    assert!(service.pictures.refused_by("asks"));
    poster(&service, &ana, "movie-550").await.unwrap();
    assert!(!service.pictures.refused_by("asks"));
}

#[test]
fn what_was_shown_is_bounded_and_the_oldest_goes_first() {
    let wanteds = Wanteds::default();
    let ana = who("ana", Role::Viewer);
    let title = |id| Wanted { kind: Kind::Tv, id };
    let last = u64::try_from(SHOWN).unwrap() + 1;
    wanteds.show(&ana, "asks", (1..last).map(title));
    // Shown again, the first is the newest.
    wanteds.show(&ana, "asks", [title(1), title(last)].into_iter());
    assert!(wanteds.was_shown(&ana, "asks", title(1)));
    assert!(!wanteds.was_shown(&ana, "asks", title(2)));
    assert!(wanteds.was_shown(&ana, "asks", title(last)));
    assert!(!wanteds.was_shown(&ana, "other", title(1)));
}
