use super::super::stand_in::{stand_in, ANA, FILM, SERIES};
use super::*;
use paapeos_core::ports::{MediaProvider, ProviderError};

#[tokio::test]
async fn films_and_series_are_searched_by_name_as_the_person_sees_them() {
    let server = stand_in(Some("ana"), 204).await;
    let found = server.media.catalog_search(" A ", 20).await.unwrap();
    let rows: Vec<_> = found
        .iter()
        .map(|one| (one.kind, one.id.as_str(), one.ids.tmdb, one.ids.tvdb))
        .collect();
    assert_eq!(
        rows,
        [
            (TitleKind::Film, FILM, Some(603), None),
            (TitleKind::Series, SERIES, Some(678), Some(12345)),
        ]
    );
    let asked = server.asked("GET /Items").query;
    // In the person's name, and at the root: never one library the key could
    // open for somebody who may not.
    assert_eq!(asked["userId"], ANA);
    assert!(!asked.contains_key("parentId"), "{asked:?}");
    assert_eq!(asked["searchTerm"], "A");
    assert_eq!(asked["includeItemTypes"], "Movie,Series");
    assert_eq!(asked["recursive"], "true");
    assert_eq!(asked["collapseBoxSetItems"], "false");
    assert_eq!(asked["limit"], "20");

    let one = server.media.catalog_search("A", 1).await.unwrap();
    assert_eq!(one.len(), 1);
}

#[tokio::test]
async fn nothing_is_listed_for_no_name_and_nothing_is_asked_without_a_person() {
    let server = stand_in(Some("ana"), 204).await;
    assert!(server
        .media
        .catalog_search("  ", 20)
        .await
        .unwrap()
        .is_empty());
    let none = server.media.catalog_find(" ", Some(603), None).await;
    assert_eq!(none.unwrap(), None);
    assert!(server.seen().is_empty());

    for user in [None, Some("nobody")] {
        let server = stand_in(user, 204).await;
        let search = server.media.catalog_search("A", 20).await;
        assert!(
            matches!(search, Err(ProviderError::Invalid(_))),
            "{search:?}"
        );
        let find = server.media.catalog_find("A", Some(603), None).await;
        assert!(find.is_err(), "{find:?}");
        assert!(server.seen().is_empty());
    }
}

#[tokio::test]
async fn a_title_is_found_by_its_id_and_never_by_its_name_alone() {
    let server = stand_in(Some("ana"), 204).await;
    // The first of the answer has the name and another id; the second has the
    // id under another name.
    let film = server.media.catalog_find("A Film", Some(603), None).await;
    assert_eq!(film.unwrap().as_deref(), Some(FILM));
    let asked = server.asked("GET /Items").query;
    assert_eq!(asked["userId"], ANA);
    assert_eq!(asked["searchTerm"], "A Film");
    assert_eq!(asked["includeItemTypes"], "Movie");
    let other = server.media.catalog_find("A Film", Some(999), None).await;
    assert_eq!(other.unwrap(), None);

    // A series goes by TheTVDB, whatever its number elsewhere says.
    server.seen();
    let series = server
        .media
        .catalog_find("A Series", Some(603), Some(12345))
        .await;
    assert_eq!(series.unwrap().as_deref(), Some(SERIES));
    assert_eq!(
        server.asked("GET /Items").query["includeItemTypes"],
        "Series"
    );
    let other = server.media.catalog_find("A Series", None, Some(678)).await;
    assert_eq!(other.unwrap(), None);

    server.seen();
    let nothing = server.media.catalog_find("A Film", None, None).await;
    assert_eq!(nothing.unwrap(), None);
    assert!(server.seen().is_empty());
}
