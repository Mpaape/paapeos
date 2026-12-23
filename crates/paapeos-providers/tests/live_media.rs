//! The media servers' catalogue and players against the real products,
//! started by the scripts of `.github/live/media` in the workflow
//! `live.yml`. Without them each test says it was skipped and passes, and
//! proves nothing.

mod live;

use paapeos_core::media_catalog::{PictureKind, ShelfKind, Title, TitleKind};
use paapeos_core::ports::ProviderError;
use std::time::Duration;

fn names(titles: &[Title]) -> Vec<&str> {
    titles.iter().map(|title| title.title.as_str()).collect()
}

/// The series, season and episode of a title, and the point reached.
fn place(title: &Title) -> (Option<&str>, Option<u32>, Option<u32>, Option<u64>) {
    (
        title.series.as_deref(),
        title.season,
        title.episode,
        title.position_secs,
    )
}

#[tokio::test]
async fn jellyfin() {
    let Some(product) = live::product("jellyfin") else {
        return;
    };
    let entry = |options: &str| {
        live::providers(&format!(
            "[[services]]\nid = \"films\"\nadapter = \"jellyfin\"\nurl = '{}'\ntoken_file = '{}'\n{options}",
            product.url,
            product.token_file()
        ))
    };

    // Two people: nothing is guessed.
    let guess = entry("").media[0].catalog_libraries().await;
    assert!(
        matches!(&guess, Err(ProviderError::Invalid(why)) if why.contains("options.user")),
        "{guess:?}"
    );

    let providers = entry("[services.options]\nuser = \"ana\"\n");
    let media = &providers.media[0];
    let libraries = media.catalog_libraries().await.expect("the libraries");
    let seen: Vec<_> = libraries
        .iter()
        .map(|l| (l.title.as_str(), l.kind.as_str()))
        .collect();
    assert_eq!(seen, [("Films", "movie"), ("Shows", "show")]);

    let films = media.catalog_titles(&libraries[0].id, 0, 30).await.unwrap();
    assert_eq!(names(&films.items), ["Paper Boat"]);
    assert_eq!(films.next_offset, None);
    let film = &films.items[0];
    assert_eq!((film.year, film.minutes), (Some(2026), Some(1)));

    let shows = &libraries[1].id;
    let first = media.catalog_titles(shows, 0, 1).await.unwrap();
    assert_eq!(names(&first.items), ["Paper Boats"]);
    assert_eq!(first.next_offset, Some(1));
    let second = media.catalog_titles(shows, 1, 1).await.unwrap();
    assert_eq!(names(&second.items), ["Paper Kites"]);
    assert_eq!(second.next_offset, None);
    let loose = media.catalog_items(shows, 0, 30).await.unwrap();
    assert_eq!(loose.items.len(), 4);

    // The series: its seasons, what was watched, the one half watched.
    let series = media.catalog_title(&first.items[0].id).await.unwrap();
    assert_eq!(series.title.library.as_ref(), Some(shows));
    assert_eq!(series.title.ids.tvdb, Some(12345));
    assert_eq!(series.title.summary.as_deref(), Some("They float."));
    let seasons: Vec<_> = series
        .children
        .iter()
        .map(|s| (s.season, s.children, s.unwatched))
        .collect();
    assert_eq!(
        seasons,
        [(Some(1), Some(1), Some(0)), (Some(2), Some(2), Some(2))]
    );
    let next = series.next.expect("the next episode");
    let begun = (Some("Paper Boats"), Some(2), Some(1), Some(20));
    assert_eq!(place(&next), begun);

    let season = media.catalog_title(&series.children[1].id).await.unwrap();
    let episodes: Vec<_> = season
        .children
        .iter()
        .map(|e| (e.episode, e.watched, e.ids.tvdb))
        .collect();
    assert_eq!(
        episodes,
        [
            (Some(1), Some(false), Some(12345)),
            (Some(2), Some(false), Some(12345))
        ]
    );
    assert_eq!(season.next.as_ref().map(place), Some(begun));
    let watched = media.catalog_title(&series.children[0].id).await.unwrap();
    assert_eq!(watched.children[0].watched, Some(true));
    assert_eq!(watched.next, None);

    // The series nobody began is not going on.
    let going_on = media.catalog_shelf(ShelfKind::Continue, 20).await.unwrap();
    assert_eq!(going_on.iter().map(place).collect::<Vec<_>>(), [begun]);
    let recent = media.catalog_shelf(ShelfKind::Recent, 20).await.unwrap();
    assert!(names(&recent).contains(&"Paper Boat"), "{recent:?}");
    assert!(recent.iter().any(|t| t.kind != TitleKind::Film));

    // An episode has its series' poster, and no picture bigger than asked.
    for item in [&film.id, &next.id] {
        let poster = media
            .catalog_picture(item, PictureKind::Poster, 320)
            .await
            .expect("a poster");
        assert_eq!(poster.content_type, "image/jpeg");
        assert!(poster.bytes.starts_with(&[0xFF, 0xD8]));
    }
    let none = media
        .catalog_picture(&film.id, PictureKind::Backdrop, 1280)
        .await;
    assert!(matches!(none, Err(ProviderError::NotFound(_))), "{none:?}");

    // By name, films and series; by id, only the title that holds it.
    let mut found = media.catalog_search("Paper", 20).await.expect("the search");
    found.sort_by(|a, b| a.title.cmp(&b.title));
    assert_eq!(names(&found), ["Paper Boat", "Paper Boats", "Paper Kites"]);
    assert_eq!(found[0].ids.tmdb, Some(999_999_603));
    for (title, tmdb, tvdb, expected) in [
        ("Paper Boat", Some(999_999_603), None, Some(&film.id)),
        ("Paper Boat", Some(999_999_604), None, None),
        ("Paper Boats", None, Some(12345), Some(&series.title.id)),
        ("Paper Kites", None, Some(12345), None),
    ] {
        let opens = media.catalog_find(title, tmdb, tvdb).await.expect("asked");
        assert_eq!(opens.as_ref(), expected, "{title} {tmdb:?} {tvdb:?}");
    }
    // Who may not see the series finds none, though the key sees everything.
    let others = entry("[services.options]\nuser = \"bo\"\n");
    let other = &others.media[0];
    let theirs = other.catalog_search("Paper", 20).await.expect("the search");
    assert_eq!(names(&theirs), ["Paper Boat"]);
    let hidden = other.catalog_find("Paper Boats", None, Some(12345)).await;
    assert_eq!(hidden.expect("asked"), None);

    // The player is listed, and told; this program's own session is not one.
    let players = media.players().await.expect("the players");
    let seen: Vec<_> = players
        .iter()
        .map(|p| (p.name.as_str(), p.platform.as_deref(), p.controllable))
        .collect();
    assert_eq!(seen, [("Samsung Smart TV", Some("tizen"), true)]);
    let tv = &players[0].id;
    let told = || std::fs::read_to_string(product.var("TOLD")).expect("what the player wrote");
    for (item, resume, ticks) in [(&next.id, true, 200_000_000), (&film.id, false, 0)] {
        let before = told().lines().count();
        media.play_on(tv, item, resume).await.expect("it plays");
        let line = live::eventually("the command", Duration::from_secs(10), || async {
            told().lines().nth(before).map(str::to_owned)
        })
        .await;
        let command: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(command["PlayCommand"], "PlayNow", "{command}");
        assert_eq!(command["StartPositionTicks"], ticks, "{command}");
        let id = command["ItemIds"][0].as_str().unwrap().replace('-', "");
        assert_eq!(&id, item);
    }
    // The command was taken and nothing reported it plays.
    assert!(!media.plays(tv, &film.id).await.expect("the sessions"));
    let gone = media
        .play_on("0123456789abcdef0123456789abcdef", &film.id, false)
        .await;
    assert!(
        matches!(gone, Err(ProviderError::Unreachable(_))),
        "{gone:?}"
    );
}
