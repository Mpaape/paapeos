use super::super::stand_in::{
    fixture, stand_in, EPISODE, FILM, SEASON, SERIES, TELEPHONE, TELEVISION,
};
use super::*;
use paapeos_core::media_players::PLATFORMS;
use paapeos_core::ports::MediaProvider;
use serde_json::json;

#[tokio::test]
async fn players_say_their_platform_and_whether_they_take_commands() {
    let server = stand_in(Some("ana"), 204).await;
    let players = server.media.players().await.unwrap();
    let rows: Vec<_> = players
        .iter()
        .map(|p| (p.name.as_str(), p.platform.as_deref(), p.controllable))
        .collect();
    assert_eq!(
        rows,
        [
            ("Samsung Smart TV", Some("tizen"), true),
            ("Bedroom", Some("android-tv"), true),
            ("Telephone", Some("android"), false),
            ("Firefox", None, true),
            ("Speakers", None, false), // plays music only
        ],
        "and not the program that only reads"
    );
    assert_eq!(players[0].id, TELEVISION);
    assert_eq!(players[0].product, "Jellyfin for Tizen");
    for app in server.media.player_apps() {
        assert!(PLATFORMS.contains(&app.platform.as_str()));
    }
    assert_eq!(server.media.application().as_deref(), Some("Jellyfin"));
}

#[test]
fn the_kind_of_device_is_read_from_the_applications_own_names() {
    for (client, device, expected) in [
        ("Jellyfin for WebOS", "LG Smart TV", Some("webos")),
        ("Jellyfin Web", "Samsung Smart TV", Some("tizen")),
        ("Android TV", "Living room", Some("android-tv")),
        ("Jellyfin Media Player", "study", Some("desktop")),
        ("Jellyfin Web", "Chrome Android", None),
        ("Jellyfin Roku", "Kitchen", None),
    ] {
        assert_eq!(platform(client, Some(device)), expected, "{client}");
    }
}

#[test]
fn no_player_is_an_answer_and_another_body_is_not() {
    assert!(parse_players(&json!([])).unwrap().is_empty());
    assert!(parse_players(&json!({ "error": "x" })).is_err());
    let odd = json!([{ "Id": "../x", "PlayableMediaTypes": ["Video"] }, { "Id": TELEVISION }]);
    assert!(parse_players(&odd).unwrap().is_empty());
}

#[tokio::test]
async fn a_title_starts_where_it_was_left_or_from_the_beginning() {
    let server = stand_in(Some("ana"), 204).await;
    let command = format!("POST /Sessions/{TELEVISION}/Playing");
    server
        .media
        .play_on(TELEVISION, EPISODE, true)
        .await
        .unwrap();
    let seen = server.seen();
    let lines: Vec<&str> = seen.iter().map(|one| one.line.as_str()).collect();
    assert_eq!(
        lines,
        [
            format!("GET /Items/{EPISODE}").as_str(),
            "GET /Sessions",
            &command
        ]
    );
    let told = &seen[2].query;
    assert_eq!(told["playCommand"], "PlayNow");
    assert_eq!(told["itemIds"], EPISODE);
    // 312 seconds.
    assert_eq!(told["startPositionTicks"], "3120000000");
    assert_eq!(told.len(), 3, "nothing else travels: {told:?}");

    server.media.play_on(TELEVISION, FILM, false).await.unwrap();
    assert_eq!(server.asked(&command).query["startPositionTicks"], "0");
}

#[tokio::test]
async fn a_player_plays_a_title_only_when_its_session_says_so() {
    let (tablet, living) = (
        "8708910c948ded5bb727cd14207b0edd",
        "f16999a93c397e54432bd0cf26cef9e1",
    );
    let film = "fe8812d465642b6d29eff51635d34928";
    let sessions: Value = serde_json::from_str(fixture!("sessions")).unwrap();
    for (player, item, plays) in [
        (tablet, film, true),
        (living, "7d33f93e6e9d1d4f3af0b69121f55da3", true), // the episode itself
        (living, "76986d19c60eea62119c0ea966e3ea6a", true), // its season
        (living, "ed25962b9f3c5d68f3aa782188d88d15", true), // its series
        (living, film, false),                              // the film of another player
        ("1fec59b8ddb8ce14bf5256a938c830d2", film, false),  // it plays nothing
        (TELEVISION, film, false),
    ] {
        let found = parse_plays(&sessions, player, item).unwrap();
        assert_eq!(found, plays, "{player} {item}");
    }
    assert!(parse_plays(&json!({ "error": "x" }), tablet, film).is_err());

    // Open, and nothing on it yet.
    let server = stand_in(Some("ana"), 204).await;
    assert!(!server.media.plays(TELEVISION, FILM).await.unwrap());
    server.asked("GET /Sessions");
}

#[tokio::test]
async fn a_player_that_left_and_one_that_refuses_read_differently() {
    let left = "00000000000000000000000000000d99";
    let server = stand_in(Some("ana"), 204).await;
    let not_listed = server.media.play_on(left, FILM, false).await.unwrap_err();
    let deaf = server
        .media
        .play_on(TELEPHONE, FILM, false)
        .await
        .unwrap_err();
    let asked = server.seen();
    assert!(asked.iter().all(|one| !one.line.starts_with("POST")));

    let command = |status| async move {
        let server = stand_in(Some("ana"), status).await;
        let told = server.media.play_on(TELEVISION, FILM, false).await;
        told.unwrap_err()
    };
    for gone in [not_listed, command(404).await] {
        assert!(matches!(gone, ProviderError::Unreachable(_)), "{gone:?}");
        assert!(gone.message().contains("no longer there"), "{gone:?}");
    }
    for (refused, says) in [
        (deaf, "takes no commands"),
        (command(400).await, "may play it"),
    ] {
        assert!(
            matches!(refused, ProviderError::Unsupported(_)),
            "{refused:?}"
        );
        assert!(refused.message().contains(says), "{refused:?}");
    }
    let key = command(401).await;
    assert!(matches!(key, ProviderError::Unauthorized(_)), "{key:?}");
}

#[tokio::test]
async fn what_is_not_an_id_or_a_film_is_never_commanded() {
    let server = stand_in(Some("ana"), 204).await;
    for (player, item) in [
        ("", FILM),
        ("../../Users", FILM),
        (TELEVISION, "../Sessions"),
        (TELEVISION, "603"),
        (TELEVISION, "00000000000000000000000000000fff"),
        (TELEVISION, SERIES),
        (TELEVISION, SEASON),
    ] {
        let told = server.media.play_on(player, item, true).await;
        assert!(told.is_err(), "{player} {item}");
    }
    let asked = server.seen();
    assert!(
        asked.iter().all(|one| !one.line.contains("Playing")),
        "{asked:?}"
    );
    assert!(fixture!("players").contains(TELEVISION));
}
