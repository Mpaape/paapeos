use super::super::stand_in::{
    fixture, stand_in, ANA, EPISODE, FILM, FILMS, SEASON, SEASON_ONE, SERIES, SHOWS,
};
use super::*;
use paapeos_core::ports::MediaProvider;
use serde_json::json;

fn names(titles: &[Title]) -> Vec<&str> {
    titles.iter().map(|title| title.title.as_str()).collect()
}

#[test]
fn the_person_is_the_only_one_or_the_one_named() {
    let users: Value = serde_json::from_str(fixture!("users")).unwrap();
    for named in ["ana", "ANA", ANA] {
        assert_eq!(choose_user(&users, Some(named)).unwrap(), ANA);
    }
    assert_eq!(
        choose_user(&json!([users[0].clone()]), None).unwrap(),
        ANA,
        "the only one needs no option"
    );
    for (users, wanted) in [
        (&users, None),
        (&users, Some("cy")),
        (&json!([]), Some("ana")),
    ] {
        let error = choose_user(users, wanted).unwrap_err();
        assert!(matches!(error, ProviderError::Invalid(_)));
        assert!(error.message().contains("set"), "{error:?}");
        assert!(error.message().contains("options.user"), "{error:?}");
    }
}

#[tokio::test]
async fn with_two_people_and_no_option_nothing_is_guessed() {
    let server = stand_in(None, 204).await;
    let shelf = server.media.catalog_shelf(ShelfKind::Continue, 20).await;
    let error = shelf.unwrap_err();
    assert!(error.message().contains("options.user"), "{error:?}");
    assert!(server.seen().is_empty());
    // Who plays does not depend on whose catalogue it is.
    assert_eq!(server.media.players().await.unwrap().len(), 5);
}

#[tokio::test]
async fn the_libraries_are_those_with_films_or_series() {
    let server = stand_in(Some("ana"), 204).await;
    let libraries = server.media.catalog_libraries().await.unwrap();
    let seen: Vec<_> = libraries
        .iter()
        .map(|l| (l.title.as_str(), l.kind.as_str()))
        .collect();
    assert_eq!(
        seen,
        [("Films", "movie"), ("Shows", "show"), ("Other", "mixed")]
    );
    assert_eq!(libraries[0].id, FILMS);
}

#[tokio::test]
async fn what_goes_on_is_what_was_begun_and_the_next_of_the_other_series() {
    let server = stand_in(Some("ana"), 204).await;
    let titles = server
        .media
        .catalog_shelf(ShelfKind::Continue, 20)
        .await
        .unwrap();
    // "The Third One" is of the series that is already there, half watched.
    assert_eq!(names(&titles), ["A Film", "The Second One", "Elsewhere"]);
    assert_eq!(titles[0].position_secs, Some(600));
    assert_eq!(titles[1].ids.tvdb, Some(12345), "the series', not its own");
    assert_eq!(titles[2].ids, TitleIds::default(), "a series not read");
    let next = server.asked("GET /Shows/NextUp").query;
    assert_eq!(next["enableResumable"], "false");
    assert_eq!(next["disableFirstEpisode"], "true");

    let few = server.media.catalog_shelf(ShelfKind::Continue, 1).await;
    assert_eq!(few.unwrap().len(), 1);
}

#[tokio::test]
async fn what_was_added_does_not_say_how_many_a_season_holds() {
    let server = stand_in(Some("ana"), 204).await;
    let titles = server
        .media
        .catalog_shelf(ShelfKind::Recent, 20)
        .await
        .unwrap();
    assert_eq!(names(&titles), ["A Film", "Season 2"]);
    assert_eq!(titles[1].kind, TitleKind::Season);
    assert_eq!(titles[1].children, None);
    assert_eq!(titles[1].unwatched, Some(2));
}

#[tokio::test]
async fn a_library_comes_in_pages_of_films_or_of_series() {
    let server = stand_in(Some("ana"), 204).await;
    let page = server.media.catalog_titles(FILMS, 0, 1).await.unwrap();
    assert_eq!(names(&page.items), ["A Film"]);
    assert_eq!(page.items[0].library.as_deref(), Some(FILMS));
    assert_eq!(page.next_offset, Some(1));
    let asked = server.asked("GET /Items").query;
    assert_eq!(asked["includeItemTypes"], "Movie");
    assert_eq!(asked["startIndex"], "0");
    assert_eq!(asked["limit"], "1");
    assert_eq!(
        server
            .media
            .catalog_titles(FILMS, 2, 1)
            .await
            .unwrap()
            .next_offset,
        None
    );
    server.seen();

    let page = server.media.catalog_titles(SHOWS, 0, 30).await.unwrap();
    assert_eq!(names(&page.items), ["A Series"]);
    assert_eq!(page.next_offset, None);
    assert_eq!(
        server.asked("GET /Items").query["includeItemTypes"],
        "Series"
    );

    let flat = server.media.catalog_items(SHOWS, 0, 30).await.unwrap();
    assert_eq!(flat.items[0].title, "A Series · The Opening");
    assert_eq!(flat.items.len(), 3, "not the one that is missing");

    let unknown = server.media.catalog_titles(SERIES, 0, 30).await;
    assert!(matches!(unknown, Err(ProviderError::NotFound(_))));
}

#[tokio::test]
async fn a_series_shows_its_seasons_and_the_episode_to_go_on_with() {
    let server = stand_in(Some("ana"), 204).await;
    let detail = server.media.catalog_title(SERIES).await.unwrap();
    assert_eq!(detail.title.kind, TitleKind::Series);
    assert_eq!(detail.title.children, Some(2));
    assert_eq!(detail.title.unwatched, Some(2));
    assert_eq!(detail.title.library.as_deref(), Some(SHOWS));
    let seasons: Vec<_> = detail
        .children
        .iter()
        .map(|s| (s.season, s.children, s.unwatched, s.ids.tvdb))
        .collect();
    assert_eq!(
        seasons,
        [
            (Some(1), Some(1), Some(0), Some(12345)),
            (Some(2), Some(3), Some(2), Some(12345)),
        ]
    );
    // As the design writes it, field by field.
    assert_eq!(
        serde_json::to_value(detail.next.unwrap()).unwrap(),
        json!({
            "id": EPISODE, "kind": "episode", "title": "The Second One", "library": SHOWS,
            "year": 2024, "summary": "What happens in The Second One.", "minutes": 24,
            "series": "A Series", "series_id": SERIES, "season": 2, "episode": 2,
            "watched": false, "position_secs": 312, "added": 1_797_789_600,
            "ids": { "tmdb": 678, "tvdb": 12345, "imdb": "tt0000800" },
            "pictures": ["poster", "backdrop", "still"]
        })
    );
}

#[tokio::test]
async fn a_season_shows_its_episodes_and_what_was_watched_of_them() {
    let server = stand_in(Some("ana"), 204).await;
    let detail = server.media.catalog_title(SEASON).await.unwrap();
    let episodes: Vec<_> = detail
        .children
        .iter()
        .map(|e| (e.episode, e.watched, e.position_secs))
        .collect();
    assert_eq!(
        episodes,
        [
            (Some(1), Some(true), None),
            (Some(2), Some(false), Some(312)),
            (Some(3), Some(false), None),
        ]
    );
    assert_eq!(detail.next.unwrap().id, EPISODE);
    let asked = server.asked(&format!("GET /Shows/{SERIES}/Episodes")).query;
    assert_eq!(asked["seasonId"], SEASON);
    assert_eq!(asked["isMissing"], "false");

    // All of the first one was watched: what is next is not in it.
    let detail = server.media.catalog_title(SEASON_ONE).await.unwrap();
    assert_eq!(names(&detail.children), ["The First One"]);
    assert_eq!(detail.next, None);
}

#[tokio::test]
async fn a_film_and_an_episode_hold_nothing() {
    let server = stand_in(Some("ana"), 204).await;
    let film = server.media.catalog_title(FILM).await.unwrap();
    assert_eq!(film.title.minutes, Some(101));
    assert_eq!(film.title.ids.imdb.as_deref(), Some("tt0133093"));
    assert_eq!(film.title.pictures, [PictureKind::Poster]);
    assert!(film.children.is_empty() && film.next.is_none());
    let episode = server.media.catalog_title(EPISODE).await.unwrap();
    assert_eq!(episode.title.ids.tvdb, Some(12345));

    server.seen();
    for item in ["../Users", "812", ""] {
        let error = server.media.catalog_title(item).await.unwrap_err();
        assert!(matches!(error, ProviderError::NotFound(_)), "{error:?}");
    }
    assert!(server.seen().is_empty());
}

#[tokio::test]
async fn a_picture_is_the_servers_at_the_width_asked_for() {
    let server = stand_in(Some("ana"), 204).await;
    for (item, kind, path) in [
        (EPISODE, PictureKind::Still, (EPISODE, "Primary")),
        (EPISODE, PictureKind::Poster, (SERIES, "Primary")),
        (EPISODE, PictureKind::Backdrop, (SERIES, "Backdrop")),
        (SEASON, PictureKind::Poster, (SERIES, "Primary")),
        (SEASON_ONE, PictureKind::Poster, (SEASON_ONE, "Primary")),
    ] {
        let picture = server.media.catalog_picture(item, kind, 480).await.unwrap();
        assert_eq!(picture.content_type, "image/jpeg");
        let asked = server.asked(&format!("GET /Items/{}/Images/{}", path.0, path.1));
        assert_eq!(asked.query["maxWidth"], "480");
    }
    let none = server
        .media
        .catalog_picture(FILM, PictureKind::Backdrop, 480)
        .await;
    assert!(matches!(none, Err(ProviderError::NotFound(_))));
    let odd = server
        .media
        .catalog_picture(FILM, PictureKind::Poster, 481)
        .await;
    assert!(matches!(odd, Err(ProviderError::Unsupported(_))));
}

#[tokio::test]
async fn a_file_is_not_played_by_paapeos_and_the_refusal_says_where() {
    let server = stand_in(Some("ana"), 204).await;
    let error = server.media.open_media(FILMS, FILM).await.err().unwrap();
    assert!(error.message().contains("application"), "{error:?}");
    // And says so beforehand, so that no screen offers it.
    assert!(!server.media.plays_here());
}

#[tokio::test]
async fn the_page_of_a_title_is_at_the_address_people_open_and_only_there() {
    let mut server = stand_in(Some("ana"), 204).await;
    server.media.catalog_title(FILM).await.unwrap();
    assert_eq!(server.media.title_page(FILM), None);
    server.media = server
        .media
        .with_public_url(Some("https://films.example.org/"));
    server.media.catalog_title(FILM).await.unwrap();
    assert_eq!(
        server.media.title_page(FILM),
        Some(format!(
            "https://films.example.org/web/index.html#/details?id={FILM}&serverId={}",
            "5e".repeat(16)
        ))
    );
    assert_eq!(server.media.title_page("../Users"), None);
}
