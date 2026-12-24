//! The richer catalogue against a stand-in server that answers as Plex does.

use super::*;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use paapeos_core::ports::MediaProvider;
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;

const TOKEN: &str = "fixture-plex-token";
/// What the stand-in never answers.
const SILENT: &str = "/library/metadata/999";
const ONDECK: &str = include_str!("../../tests/fixtures/plex/ondeck.json");
const RECENT: &str = include_str!("../../tests/fixtures/plex/recent.json");
const SERIES_ALL: &str = include_str!("../../tests/fixtures/plex/series-all.json");
const SERIES: &str = include_str!("../../tests/fixtures/plex/series.json");
const SEASONS: &str = include_str!("../../tests/fixtures/plex/seasons.json");
const EPISODES: &str = include_str!("../../tests/fixtures/plex/episodes.json");
const FILM: &str = include_str!("../../tests/fixtures/plex/film.json");

/// What the stand-in answers, by path, and what it was asked.
#[derive(Default)]
struct Stand {
    answers: Mutex<HashMap<String, (String, Vec<u8>)>>,
    asked: Mutex<Vec<String>>,
}

impl Stand {
    fn answer(&self, path: &str, content_type: &str, body: impl Into<Vec<u8>>) {
        self.answers
            .lock()
            .unwrap()
            .insert(path.to_owned(), (content_type.to_owned(), body.into()));
    }

    fn json(&self, path: &str, body: impl Into<Vec<u8>>) {
        self.answer(path, "application/json", body);
    }

    /// The requests made for `path`, with their queries.
    fn asked(&self, path: &str) -> Vec<String> {
        self.asked
            .lock()
            .unwrap()
            .iter()
            .filter(|asked| asked.split('?').next() == Some(path))
            .cloned()
            .collect()
    }
}

async fn serve(State(stand): State<Arc<Stand>>, uri: Uri, headers: HeaderMap) -> Response {
    assert_eq!(headers["x-plex-token"], TOKEN);
    assert!(!uri.to_string().contains(TOKEN));
    stand.asked.lock().unwrap().push(uri.to_string());
    if uri.path() == SILENT {
        std::future::pending::<()>().await;
    }
    match stand.answers.lock().unwrap().get(uri.path()) {
        Some((content_type, body)) => {
            ([("content-type", content_type.clone())], body.clone()).into_response()
        }
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

struct House {
    stand: Arc<Stand>,
    plex: Plex,
    token_file: PathBuf,
}

impl Drop for House {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.token_file);
    }
}

async fn house(name: &str) -> House {
    let stand = Arc::new(Stand::default());
    stand.json(
        "/library/sections",
        json!({"MediaContainer": {"Directory": [
            {"key": "1", "title": "Films", "type": "movie"},
            {"key": "2", "title": "Series", "type": "show"},
            {"key": "9", "title": "Music", "type": "artist"},
        ]}})
        .to_string(),
    );
    stand.json("/library/onDeck", ONDECK);
    stand.json("/library/recentlyAdded", RECENT);
    stand.json("/library/sections/2/all", SERIES_ALL);
    stand.json("/library/metadata/800", SERIES);
    stand.json("/library/metadata/800/children", SEASONS);
    stand.json("/library/metadata/802/children", EPISODES);
    stand.json("/library/metadata/5", FILM);
    stand.json(
        "/library/metadata/802",
        json!({"MediaContainer": {"librarySectionID": 2, "Metadata": [{
            "ratingKey": "802", "type": "season", "title": "Season 2", "index": 2,
            "parentRatingKey": "800", "parentTitle": "A Series", "leafCount": 4,
            "viewedLeafCount": 1, "thumb": "/library/metadata/802/thumb/1766000000",
            "OnDeck": {"Metadata": {
                "ratingKey": "812", "type": "episode", "title": "The Second One", "index": 3,
                "parentIndex": 2, "grandparentRatingKey": "800"
            }}
        }]}})
        .to_string(),
    );
    let app = axum::Router::new()
        .fallback(serve)
        .with_state(stand.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let token_file =
        std::env::temp_dir().join(format!("paapeos-plex-titles-{name}-{}", std::process::id()));
    std::fs::write(&token_file, TOKEN).unwrap();
    let plex = Plex::new(
        reqwest::Client::new(),
        &format!("http://{address}"),
        None,
        token_file.clone(),
    )
    .with_catalog_id("films");
    House {
        stand,
        plex,
        token_file,
    }
}

#[tokio::test]
async fn continue_watching_says_the_point_reached_and_the_ids_of_the_series() {
    let house = house("continue").await;
    let titles = house
        .plex
        .catalog_shelf(ShelfKind::Continue, 20)
        .await
        .unwrap();
    let [episode, film] = titles.as_slice() else {
        panic!("{titles:?}");
    };
    assert_eq!(
        serde_json::to_value(episode).unwrap(),
        json!({
            "id": "812", "kind": "episode", "title": "The Second One", "library": "2",
            "year": 2024, "summary": "Somebody opens the door.", "minutes": 24,
            "series": "A Series", "series_id": "800", "season": 2, "episode": 3,
            "watched": false, "position_secs": 312, "added": 1_766_000_000_u64,
            "ids": {"tmdb": 55, "tvdb": 12345},
            "pictures": ["poster", "backdrop", "still"]
        })
    );
    assert_eq!(film.kind, TitleKind::Film);
    assert_eq!(film.position_secs, Some(2520));
    assert_eq!(film.minutes, Some(91));
    assert_eq!(film.ids.tmdb, Some(94));
    assert_eq!(film.ids.imdb.as_deref(), Some("tt0000094"));
    assert_eq!(film.pictures, [PictureKind::Poster, PictureKind::Backdrop]);
    assert_eq!(
        house.stand.asked("/library/onDeck"),
        ["/library/onDeck?includeGuids=1&X-Plex-Container-Start=0&X-Plex-Container-Size=40"]
    );
    // The series is read once, however often its episodes are listed.
    house
        .plex
        .catalog_shelf(ShelfKind::Continue, 20)
        .await
        .unwrap();
    assert_eq!(house.stand.asked("/library/metadata/800").len(), 1);
}

#[tokio::test]
async fn a_shelf_given_up_on_keeps_the_series_it_had_read() {
    let house = house("slow").await;
    let episode = |id: &str, series: &str| {
        json!({"ratingKey": id, "type": "episode", "title": "x", "index": 1,
               "parentIndex": 1, "grandparentRatingKey": series})
    };
    house.stand.json(
        "/library/onDeck",
        json!({"MediaContainer": {"Metadata": [episode("1", "800"), episode("2", "999")]}})
            .to_string(),
    );
    let shelf = house.plex.catalog_shelf(ShelfKind::Continue, 20);
    let given_up = tokio::time::timeout(std::time::Duration::from_millis(500), shelf).await;
    assert!(given_up.is_err());
    assert_eq!(house.plex.series.known()["800"].ids.tvdb, Some(12345));
}

#[tokio::test]
async fn a_series_matched_later_gets_its_ids() {
    let house = house("later").await;
    house.stand.json(
        "/library/metadata/800",
        json!({"MediaContainer": {"Metadata": [
            {"ratingKey": "800", "type": "show", "title": "A Series"}
        ]}})
        .to_string(),
    );
    let episode = json!({"ratingKey": "1", "type": "episode", "title": "x", "index": 1,
                         "parentIndex": 1, "grandparentRatingKey": "800"});
    let mut titles = vec![title(&episode, None).unwrap()];
    let reads = || house.stand.asked("/library/metadata/800").len();
    house.plex.series_ids_after(&mut titles, ASK_AGAIN).await;
    assert_eq!((titles[0].ids.tvdb, reads()), (None, 1));

    // Matched now. It is not asked again at once, and is after the wait.
    house.stand.json("/library/metadata/800", SERIES);
    house.plex.series_ids_after(&mut titles, ASK_AGAIN).await;
    assert_eq!((titles[0].ids.tvdb, reads()), (None, 1));
    house
        .plex
        .series_ids_after(&mut titles, Duration::ZERO)
        .await;
    assert_eq!((titles[0].ids.tvdb, reads()), (Some(12345), 2));
    // One with ids stays.
    house
        .plex
        .series_ids_after(&mut titles, Duration::ZERO)
        .await;
    assert_eq!((titles[0].ids.tvdb, reads()), (Some(12345), 2));
}

#[tokio::test]
async fn recently_added_has_seasons_and_films_and_no_music() {
    let house = house("recent").await;
    let titles = house
        .plex
        .catalog_shelf(ShelfKind::Recent, 20)
        .await
        .unwrap();
    let [season, film] = titles.as_slice() else {
        panic!("{titles:?}");
    };
    assert_eq!(season.kind, TitleKind::Season);
    assert_eq!(season.series.as_deref(), Some("Dark Bay"));
    assert_eq!(season.series_id.as_deref(), Some("900"));
    assert_eq!(season.season, Some(3));
    assert_eq!((season.children, season.unwatched), (Some(8), Some(8)));
    assert_eq!(season.summary, None);
    assert_eq!(season.watched, None);
    // Its series could not be read: the ids are unknown, the title is shown.
    assert_eq!(season.ids, TitleIds::default());
    assert_eq!(film.title, "Night Ferry");
    assert_eq!(film.pictures, [PictureKind::Poster]);
    let one = house
        .plex
        .catalog_shelf(ShelfKind::Recent, 1)
        .await
        .unwrap();
    assert_eq!(one.len(), 1);
}

#[tokio::test]
async fn a_series_library_lists_series_a_page_at_a_time() {
    let house = house("library").await;
    let page = house.plex.catalog_titles("2", 0, 2).await.unwrap();
    assert_eq!(page.next_offset, Some(2));
    let [first, second] = page.items.as_slice() else {
        panic!("{page:?}");
    };
    assert_eq!(first.kind, TitleKind::Series);
    assert_eq!(first.library.as_deref(), Some("2"));
    assert_eq!((first.children, first.unwatched), (Some(2), Some(3)));
    assert_eq!(first.ids.tvdb, Some(12345));
    assert_eq!(second.unwatched, Some(24));
    assert_eq!(
        house.stand.asked("/library/sections/2/all"),
        ["/library/sections/2/all?type=2&includeGuids=1&X-Plex-Container-Start=0&X-Plex-Container-Size=2"]
    );
    // A film library asks for films; music is no library of this catalogue.
    house.stand.json(
        "/library/sections/1/all",
        json!({"MediaContainer": {"totalSize": 0}}).to_string(),
    );
    let films = house.plex.catalog_titles("1", 0, 2).await.unwrap();
    assert_eq!(films, TitlePage::default());
    assert!(house.stand.asked("/library/sections/1/all")[0].contains("type=1&"));
    for library in ["9", "77", "../2"] {
        assert!(matches!(
            house.plex.catalog_titles(library, 0, 2).await,
            Err(ProviderError::NotFound(_))
        ));
    }
}

#[tokio::test]
async fn a_series_answers_its_seasons_and_the_episode_to_watch_next() {
    let house = house("series").await;
    let detail = house.plex.catalog_title("800").await.unwrap();
    assert_eq!(detail.title.kind, TitleKind::Series);
    assert_eq!(detail.title.unwatched, Some(3));
    let seasons: Vec<_> = detail
        .children
        .iter()
        .map(|season| (season.id.as_str(), season.season, season.unwatched))
        .collect();
    assert_eq!(
        seasons,
        [("801", Some(1), Some(0)), ("802", Some(2), Some(3))]
    );
    assert!(detail
        .children
        .iter()
        .all(|season| season.ids.tvdb == Some(12345)));
    let next = detail.next.unwrap();
    assert_eq!((next.id.as_str(), next.episode), ("812", Some(3)));
    assert_eq!(next.position_secs, Some(312));
    assert_eq!(next.ids.tvdb, Some(12345));
    assert_eq!(
        house.stand.asked("/library/metadata/800"),
        ["/library/metadata/800?includeGuids=1&includeOnDeck=1"]
    );
}

#[tokio::test]
async fn a_season_answers_its_episodes_and_a_film_nothing_more() {
    let house = house("season").await;
    let detail = house.plex.catalog_title("802").await.unwrap();
    assert_eq!(detail.title.series_id.as_deref(), Some("800"));
    let episodes: Vec<_> = detail
        .children
        .iter()
        .map(|episode| (episode.episode, episode.minutes, episode.watched))
        .collect();
    assert_eq!(
        episodes,
        [
            (Some(1), Some(24), Some(true)),
            (Some(3), Some(24), Some(false)),
            (Some(4), Some(24), Some(false)),
        ]
    );
    assert!(detail
        .children
        .iter()
        .all(|episode| episode.season == Some(2) && episode.ids.tvdb == Some(12345)));
    // What the on-deck entry leaves out comes from the season.
    let next = detail.next.unwrap();
    assert_eq!(next.series.as_deref(), Some("A Series"));
    assert_eq!(next.ids.tvdb, Some(12345));

    let film = house.plex.catalog_title("5").await.unwrap();
    assert_eq!(film.title.kind, TitleKind::Film);
    assert_eq!(film.title.watched, Some(true));
    assert_eq!(film.title.library.as_deref(), Some("1"));
    assert_eq!(film.title.ids.tmdb, Some(94));
    assert!(film.next.is_none() && film.children.is_empty());
    for item in ["404", "5/../800", "abc", ""] {
        assert!(matches!(
            house.plex.catalog_title(item).await,
            Err(ProviderError::NotFound(_))
        ));
    }
}

#[tokio::test]
async fn pictures_come_sized_from_the_resizer_by_the_items_own_path() {
    let house = house("pictures").await;
    house
        .stand
        .answer("/photo/:/transcode", "image/jpeg", "jpg");
    house.stand.json("/library/metadata/812", EPISODES);
    let poster = house
        .plex
        .catalog_picture("812", PictureKind::Poster, 320)
        .await
        .unwrap();
    assert_eq!(poster.content_type, "image/jpeg");
    assert_eq!(poster.bytes, b"jpg");
    house
        .plex
        .catalog_picture("812", PictureKind::Still, 480)
        .await
        .unwrap();
    house
        .plex
        .catalog_picture("5", PictureKind::Backdrop, 1280)
        .await
        .unwrap();
    assert_eq!(
        house.stand.asked("/photo/:/transcode"),
        [
            "/photo/:/transcode?url=%2Flibrary%2Fmetadata%2F800%2Fthumb%2F1766000000&width=320&height=480&minSize=1",
            "/photo/:/transcode?url=%2Flibrary%2Fmetadata%2F812%2Fthumb%2F1766000000&width=480&height=270&minSize=1",
            "/photo/:/transcode?url=%2Flibrary%2Fmetadata%2F5%2Fart%2F1766000000&width=1280&height=720&minSize=1",
        ]
    );
}

#[tokio::test]
async fn a_picture_is_refused_outside_its_bounds() {
    let house = house("refusals").await;
    house.stand.answer("/photo/:/transcode", "image/png", "png");
    let poster = |item: &'static str, width: u32| {
        house.plex.catalog_picture(item, PictureKind::Poster, width)
    };
    // A width that is not offered, an item that is not a number, a film's
    // still: nothing is asked of the resizer.
    assert!(matches!(
        poster("5", 321).await,
        Err(ProviderError::Unsupported(_))
    ));
    assert!(matches!(
        poster("../5", 320).await,
        Err(ProviderError::NotFound(_))
    ));
    assert!(matches!(
        house
            .plex
            .catalog_picture("5", PictureKind::Still, 320)
            .await,
        Err(ProviderError::NotFound(_))
    ));
    // A photo of a photo library is no title, whatever path it names.
    let entry = |kind: &str, thumb: &str| {
        json!({"MediaContainer": {"Metadata": [
            {"ratingKey": "5", "type": kind, "title": "x", "thumb": thumb}
        ]}})
        .to_string()
    };
    house.stand.json(
        "/library/metadata/5",
        entry("photo", "/library/metadata/5/thumb/1"),
    );
    assert!(poster("5", 320).await.is_err());
    for path in [
        "/library/parts/1/file.jpg",
        "/library/metadata/../../:/prefs",
        "/library/metadata/5/thumb?X=1",
        "/library/metadata/5/thumb#x",
        "/library/metadata/%2e%2e/thumb",
        "/library/metadata/x://y",
        "http://example.org/library/metadata/5/thumb",
        "//example.org/a.jpg",
    ] {
        house
            .stand
            .json("/library/metadata/5", entry("movie", path));
        assert!(
            matches!(poster("5", 320).await, Err(ProviderError::NotFound(_))),
            "{path}"
        );
    }
    assert!(house.stand.asked("/photo/:/transcode").is_empty());

    // What the resizer answers is held to being a small picture.
    house.stand.json("/library/metadata/5", FILM);
    assert!(poster("5", 320).await.is_ok());
    for content_type in ["image/svg+xml", "text/html", "image/gif"] {
        house
            .stand
            .answer("/photo/:/transcode", content_type, "<svg/>");
        assert!(matches!(
            poster("5", 320).await,
            Err(ProviderError::Invalid(_))
        ));
    }
    house
        .stand
        .answer("/photo/:/transcode", "image/webp", vec![0; PICTURE_MAX + 1]);
    assert!(matches!(
        poster("5", 320).await,
        Err(ProviderError::Invalid(_))
    ));
    house
        .stand
        .answer("/photo/:/transcode", "image/webp", vec![0; PICTURE_MAX]);
    assert_eq!(poster("5", 320).await.unwrap().bytes.len(), PICTURE_MAX);
}

#[test]
fn no_title_holds_an_address_or_a_token() {
    for body in [ONDECK, RECENT, SERIES_ALL, SERIES, SEASONS, EPISODES, FILM] {
        let body: Value = serde_json::from_str(body).unwrap();
        for entry in list(&body, "Metadata").unwrap() {
            if let Some(title) = title(entry, None) {
                let text = serde_json::to_string(&title).unwrap();
                assert!(!text.contains("/library/"), "{text}");
                assert!(!text.contains("plex://"), "{text}");
            }
        }
    }
}

#[tokio::test]
async fn the_page_of_a_title_is_at_the_address_people_open_and_only_there() {
    let mut house = house("page").await;
    house.stand.json(
        "/identity",
        include_str!("../../tests/fixtures/plex/identity.json"),
    );
    // Without the address for people there is no link, and nothing is asked.
    house.plex.catalog_title("5").await.unwrap();
    assert_eq!(house.plex.title_page("5"), None);
    assert!(house.stand.asked("/identity").is_empty());
    let open = std::mem::replace(
        &mut house.plex,
        Plex::new(reqwest::Client::new(), "http://192.0.2.1", None, "".into()),
    );
    house.plex = open.with_public_url(Some("https://films.example.org/"));
    // Before the server said which it is, there is nothing to write.
    assert_eq!(house.plex.title_page("5"), None);
    house.plex.catalog_title("5").await.unwrap();
    house.plex.catalog_title("5").await.unwrap();
    assert_eq!(
        house.plex.title_page("5").as_deref(),
        Some("https://films.example.org/web/index.html#!/server/0123456789abcdef0123456789abcdef/details?key=%2Flibrary%2Fmetadata%2F5")
    );
    assert_eq!(house.plex.title_page("../5"), None);
    assert_eq!(house.stand.asked("/identity").len(), 1);
}
