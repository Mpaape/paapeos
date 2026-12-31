use super::*;
use paapeos_core::access::Subject;
use paapeos_core::async_trait;
use paapeos_core::media_catalog::{CatalogLibrary, TitleIds, TitleKind};
use paapeos_core::model::{Library, Playback, Principal, Role};
use paapeos_core::ports::{Providers, Sourced};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

/// A media server written for the test.
#[derive(Default)]
struct Server {
    id: &'static str,
    /// Which call fails: `libraries`, `continue`, or `all`.
    down: &'static str,
    /// Whether nothing was started yet.
    nothing_started: bool,
    /// Whether its titles play only in its own application.
    own_application_only: bool,
    pictures_read: AtomicUsize,
}

fn title(id: &str, pictures: &[PictureKind]) -> Title {
    Title {
        id: id.into(),
        kind: TitleKind::Film,
        title: format!("Title {id}"),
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
        watched: Some(false),
        position_secs: None,
        added: None,
        ids: TitleIds::default(),
        pictures: pictures.to_vec(),
    }
}

fn unreachable_server() -> ProviderError {
    ProviderError::Unreachable("media: unreachable".into())
}

#[async_trait]
impl MediaProvider for Server {
    fn name(&self) -> String {
        format!("The {}", self.id)
    }
    async fn libraries(&self) -> ProviderResult<Vec<Library>> {
        Ok(Vec::new())
    }
    async fn playing(&self) -> ProviderResult<Vec<Playback>> {
        Ok(Vec::new())
    }
    fn catalog_id(&self) -> Option<&str> {
        Some(self.id)
    }
    fn plays_here(&self) -> bool {
        !self.own_application_only
    }
    async fn catalog_libraries(&self) -> ProviderResult<Vec<CatalogLibrary>> {
        if self.down == "all" {
            // Never answers: the time limit does.
            std::future::pending::<()>().await;
        }
        if self.down == "libraries" {
            return Err(unreachable_server());
        }
        Ok([
            ("3", "Animes", "show"),
            ("1", "Films", "movie"),
            ("2", "Empty", "movie"),
        ]
        .map(|(id, title, kind)| CatalogLibrary {
            id: id.into(),
            title: title.into(),
            kind: kind.into(),
        })
        .to_vec())
    }
    async fn catalog_shelf(&self, shelf: ShelfKind, limit: usize) -> ProviderResult<Vec<Title>> {
        assert_eq!(limit, SHELF);
        match shelf {
            ShelfKind::Continue if self.down == "continue" => Err(unreachable_server()),
            ShelfKind::Continue if self.nothing_started => Ok(Vec::new()),
            ShelfKind::Continue => Ok(vec![title("10", &[])]),
            ShelfKind::Recent => Ok(vec![
                title("20", &[PictureKind::Poster]),
                title("21", &[PictureKind::Backdrop]),
            ]),
        }
    }
    async fn catalog_titles(
        &self,
        library: &str,
        offset: usize,
        limit: usize,
    ) -> ProviderResult<TitlePage> {
        assert!(limit <= 100);
        let items = match library {
            "2" => Vec::new(),
            _ => vec![title(&format!("{library}0"), &[])],
        };
        Ok(TitlePage {
            items,
            next_offset: (library == "1").then_some(offset + limit),
        })
    }
    async fn catalog_picture(
        &self,
        item: &str,
        _kind: PictureKind,
        width: u32,
    ) -> ProviderResult<Picture> {
        self.pictures_read.fetch_add(1, Ordering::SeqCst);
        let picture = |content_type: &str, length| {
            Ok(Picture {
                content_type: content_type.into(),
                bytes: vec![u8::try_from(width % 251).unwrap(); length],
            })
        };
        match item {
            "none" => Err(ProviderError::NotFound("media: no picture".into())),
            "never" => Err(ProviderError::Unsupported("media: no pictures".into())),
            "off" => Err(unreachable_server()),
            "slow" => std::future::pending().await,
            "page" => picture("text/html", 1),
            "huge" => picture("image/jpeg", PICTURE_MAX + 1),
            _ => picture("image/jpeg", 3),
        }
    }
}

fn server(id: &'static str) -> Arc<Server> {
    Arc::new(Server {
        id,
        ..Server::default()
    })
}

fn service(servers: &[Arc<Server>]) -> Service {
    let providers = Providers {
        media: servers
            .iter()
            .map(|server| Sourced::new(server.id, server.clone() as Arc<dyn MediaProvider>))
            .collect(),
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

fn viewer() -> Asker {
    Asker::person(who("vi", Role::Viewer))
}

fn shelf_ids(home: &MediaHome) -> Vec<(&str, &str)> {
    home.shelves
        .iter()
        .map(|shelf| (shelf.source.as_str(), shelf.id.as_str()))
        .collect()
}

#[tokio::test]
async fn the_home_is_continue_recent_and_a_shelf_for_each_library_that_holds_something() {
    let home = service(&[server("films")])
        .media_home(&viewer())
        .await
        .unwrap();
    assert_eq!(
        shelf_ids(&home),
        [
            ("films", "continue"),
            ("films", "recent"),
            ("films", "films/3"),
            ("films", "films/1"),
        ]
    );
    let films = &home.shelves[3];
    assert_eq!(films.kind, HomeShelfKind::Library);
    assert_eq!(films.title.as_deref(), Some("Films"));
    assert_eq!(films.library.as_deref(), Some("1"));
    assert_eq!(films.library_kind.as_deref(), Some("movie"));
    assert!(films.more);
    assert!(!home.shelves[0].more && !home.shelves[2].more);
    let hero = home.hero.unwrap();
    assert_eq!(
        (hero.source.as_str(), hero.title.id.as_str()),
        ("films", "10")
    );
    assert_eq!(home.sources.len(), 1);
    assert_eq!(home.sources[0].name, "The films");
    assert_eq!(home.sources[0].error, None);
}

#[tokio::test]
async fn with_nothing_to_continue_the_hero_is_a_recent_title_with_a_backdrop() {
    let quiet = Arc::new(Server {
        id: "films",
        nothing_started: true,
        ..Server::default()
    });
    let home = service(&[quiet]).media_home(&viewer()).await.unwrap();
    assert_eq!(home.shelves[0].id, "recent", "an empty shelf is left out");
    assert_eq!(home.hero.unwrap().title.id, "21");
}

#[tokio::test]
async fn a_source_that_fails_keeps_the_others() {
    let down = |id, down| {
        Arc::new(Server {
            id,
            down,
            ..Server::default()
        })
    };
    let home = service(&[
        down("gone", "libraries"),
        down("slow", "all"),
        down("half", "continue"),
        server("films"),
    ])
    .media_home(&viewer())
    .await
    .unwrap();
    let errors: Vec<_> = home
        .sources
        .iter()
        .map(|source| (source.id.as_str(), source.error.is_some()))
        .collect();
    assert_eq!(
        errors,
        [
            ("gone", true),
            ("slow", true),
            ("half", true),
            ("films", false)
        ]
    );
    // The shelves of each source follow one another; a shelf that failed
    // alone is the only one missing.
    assert_eq!(
        shelf_ids(&home),
        [
            ("half", "recent"),
            ("half", "half/3"),
            ("half", "half/1"),
            ("films", "continue"),
            ("films", "recent"),
            ("films", "films/3"),
            ("films", "films/1"),
        ]
    );
    assert_eq!(home.hero.unwrap().source, "films");
}

#[tokio::test]
async fn pictures_are_read_once_and_only_as_the_boundary_allows() {
    let films = server("films");
    let service = service(std::slice::from_ref(&films));
    let who = viewer();
    let read = |item: &'static str, width| {
        service.media_picture(&who, "films", item, PictureKind::Poster, width)
    };
    assert_eq!(read("1", 320).await.unwrap().bytes.len(), 3);
    assert_eq!(read("1", 320).await.unwrap().content_type, "image/jpeg");
    assert_eq!(films.pictures_read.load(Ordering::SeqCst), 1);
    read("1", 480).await.unwrap();
    assert_eq!(films.pictures_read.load(Ordering::SeqCst), 2);
    assert!(matches!(
        read("1", 321).await,
        Err(ProviderError::Unsupported(_))
    ));
    assert_eq!(films.pictures_read.load(Ordering::SeqCst), 2);
    for item in ["page", "huge"] {
        assert!(matches!(
            read(item, 320).await,
            Err(ProviderError::Invalid(_))
        ));
    }
}

#[tokio::test]
async fn that_there_is_no_picture_is_asked_once_and_a_failure_again() {
    let films = server("films");
    let service = service(std::slice::from_ref(&films));
    let who = viewer();
    let asked = || films.pictures_read.swap(0, Ordering::SeqCst);
    for (item, times) in [("none", 1), ("never", 1), ("off", 10), ("page", 10)] {
        for _ in 0..10 {
            let read = service.media_picture(&who, "films", item, PictureKind::Poster, 320);
            let error = read.await.unwrap_err();
            assert_eq!(matches!(error, ProviderError::NotFound(_)), item == "none");
            let never = matches!(error, ProviderError::Unsupported(_));
            assert_eq!(never, item == "never");
        }
        assert_eq!(asked(), times, "{item}");
    }
    for _ in 0..2 {
        let read = service.media_picture(&who, "films", "slow", PictureKind::Poster, 320);
        assert!(matches!(read.await, Err(ProviderError::Timeout(_))));
    }
    assert_eq!(asked(), 2);
}

#[tokio::test]
async fn a_group_of_pictures_says_which_are_missing_and_leaves_out_the_unanswered() {
    let films = server("films");
    let service = service(std::slice::from_ref(&films));
    let who = viewer();
    let group = |items: &[&str]| {
        let items: Vec<String> = items.iter().map(|item| (*item).to_owned()).collect();
        let (service, who) = (&service, &who);
        async move {
            service
                .media_pictures(who, "films", &items, PictureKind::Poster, 320)
                .await
        }
    };
    let answer = group(&["1", "none", "off", "2", "1", "page"])
        .await
        .unwrap();
    let found: Vec<_> = answer.pictures.iter().map(|(item, _)| item).collect();
    assert_eq!(found, ["1", "2"]);
    assert_eq!(answer.missing, ["none", "page"]);
    assert!(matches!(
        group(&["off"]).await,
        Err(ProviderError::Unreachable(_))
    ));
    let many: Vec<String> = (0..=PICTURES_AT_MOST)
        .map(|item| item.to_string())
        .collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    assert!(matches!(
        group(&many).await,
        Err(ProviderError::Unsupported(_))
    ));
    assert!(group(&many[..PICTURES_AT_MOST]).await.is_ok());
}

#[tokio::test]
async fn the_cache_keeps_only_so_many() {
    let cache = PictureCache::default();
    let key = |item: usize| ("films".into(), item.to_string(), PictureKind::Poster, 320);
    let picture = Picture {
        content_type: "image/png".into(),
        bytes: vec![1],
    };
    for item in 0..=KEPT {
        cache.put(key(item), picture.clone());
        cache.put(key(item), picture.clone());
    }
    assert!(cache.get(&key(0)).is_none());
    assert!(cache.get(&key(1)).is_some() && cache.get(&key(KEPT)).is_some());
    assert_eq!(cache.lock().pictures.len(), KEPT);
}

#[test]
fn the_cache_keeps_only_so_many_bytes() {
    let cache = PictureCache::default();
    let key = |item: usize| {
        (
            "films".into(),
            item.to_string(),
            PictureKind::Backdrop,
            1280,
        )
    };
    let picture = |length| Picture {
        content_type: "image/png".into(),
        bytes: vec![1; length],
    };
    let fit = KEPT_BYTES / PICTURE_MAX;
    for item in 0..fit {
        cache.put(key(item), picture(PICTURE_MAX));
    }
    assert_eq!(cache.lock().bytes, KEPT_BYTES);
    // One put again takes the place of itself, and is the newest.
    cache.put(key(0), picture(PICTURE_MAX));
    assert_eq!(cache.lock().pictures.len(), fit);
    cache.put(key(0), picture(1));
    assert_eq!(cache.lock().bytes, KEPT_BYTES - PICTURE_MAX + 1);
    cache.put(key(fit), picture(PICTURE_MAX));
    assert!(cache.get(&key(1)).is_none());
    assert!(cache.get(&key(0)).is_some() && cache.get(&key(2)).is_some());
    let kept = cache.lock();
    assert_eq!(kept.pictures.len(), fit);
    assert_eq!(kept.order.len(), fit);
    let bytes: usize = kept.pictures.values().map(|(_, one)| one.bytes.len()).sum();
    assert_eq!(kept.bytes, bytes);
}

#[test]
fn only_so_many_missing_pictures_are_remembered() {
    let cache = PictureCache::default();
    let key = |item: usize| ("asks".into(), item.to_string(), PictureKind::Poster, 320);
    for item in 0..=NONE_KEPT {
        cache.put_none(key(item), ProviderError::NotFound("none".into()));
    }
    assert_eq!(cache.lock().none.len(), NONE_KEPT);
    assert!(cache.none(&key(NONE_KEPT)).is_some());
}

#[test]
fn a_source_that_serves_no_pictures_is_asked_again_soon_and_told_meanwhile() {
    let cache = PictureCache::default();
    let key = |source: &str, item: &str| {
        let (source, item) = (source.to_owned(), item.to_owned());
        (source, item, PictureKind::Poster, 320)
    };
    let refusal = || ProviderError::Unsupported("no pictures".into());
    let later = |seconds: u64| {
        for (said, _) in cache.lock().none.values_mut() {
            *said = said
                .checked_sub(Duration::from_secs(seconds))
                .expect("the clock goes that far back");
        }
    };
    cache.put_none(key("asks", "movie-1"), refusal());
    let none = ProviderError::NotFound("no such picture".into());
    cache.put_none(key("films", "2"), none);
    assert!(cache.none(&key("asks", "movie-1")).is_some());
    assert!(cache.refused_by("asks") && !cache.refused_by("films"));
    // A minute on it is asked again; that a title has no picture still holds.
    later(REFUSED_FOR.as_secs());
    assert!(cache.none(&key("asks", "movie-1")).is_none());
    assert!(cache.none(&key("films", "2")).is_some());
    assert!(cache.refused_by("asks"), "nothing else was heard of it");
    // The first picture that comes takes the refusal back.
    let picture = Picture {
        content_type: "image/webp".into(),
        bytes: vec![0],
    };
    cache.put(key("asks", "movie-3"), picture);
    assert!(!cache.refused_by("asks"));
}

#[tokio::test]
async fn a_member_reads_only_a_source_in_their_view() {
    let films = server("films");
    let other = server("other");
    let lab =
        Arc::new(service(&[films.clone(), other]).with_access(
            toml::from_str("[services.films]\npeople = { sam = \"read\" }\n").unwrap(),
        ));
    let sam = who("sam", Role::Member);
    let asker = Asker::person(sam.clone());
    // Outside a view cut for them, a member browses nothing; nobody at all
    // does.
    for asker in [&asker, &Asker::nobody()] {
        assert!(matches!(
            lab.media_home(asker).await,
            Err(ProviderError::Unauthorized(_))
        ));
    }
    let view = Arc::new(lab.viewed(&lab.visible_to(&Subject::person(&sam))));
    let home = view.media_home(&asker).await.unwrap();
    assert_eq!(home.sources.len(), 1);
    assert_eq!(home.sources[0].id, "films");
    // A picture somebody else had read is still not theirs.
    lab.media_picture(&viewer(), "other", "1", PictureKind::Poster, 320)
        .await
        .unwrap();
    for source in ["other", "nowhere"] {
        assert!(matches!(
            view.media_picture(&asker, source, "1", PictureKind::Poster, 320)
                .await,
            Err(ProviderError::NotFound(_))
        ));
        assert!(matches!(
            view.media_titles(&asker, source, "1", 0, 30).await,
            Err(ProviderError::NotFound(_))
        ));
        assert!(matches!(
            view.media_title(&asker, source, "1").await,
            Err(ProviderError::NotFound(_))
        ));
    }
    assert!(view
        .media_picture(&asker, "films", "1", PictureKind::Poster, 320)
        .await
        .is_ok());
    assert!(view
        .media_titles(&asker, "films", "1", 0, 500)
        .await
        .is_ok());
}

/// The flat catalogue, which the television reads before it offers to play.
#[tokio::test]
async fn each_source_says_whether_paapeos_plays_it() {
    let other = Arc::new(Server {
        id: "house",
        own_application_only: true,
        ..Server::default()
    });
    let catalog = service(&[server("films"), other])
        .media_catalog(&viewer())
        .await
        .unwrap();
    let said: Vec<_> = catalog
        .sources
        .iter()
        .map(|source| (source.id.as_str(), source.plays_here))
        .collect();
    assert_eq!(said, [("films", true), ("house", false)]);
    // A server that does not say is one that plays.
    let older = serde_json::json!({"id": "films", "name": "Films", "libraries": []});
    let older: paapeos_core::media_catalog::CatalogSource = serde_json::from_value(older).unwrap();
    assert!(older.plays_here);
}
