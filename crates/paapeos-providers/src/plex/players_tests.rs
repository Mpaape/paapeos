use super::*;
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use paapeos_core::media_players::PLATFORMS;
use paapeos_core::ports::MediaProvider;
use reqwest::Client;
use serde_json::json;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

const TOKEN: &str = "fixture-plex-token";
const TEMPORARY: &str = "transient-00000000-0000-4000-8000-000000000000";
const SERVER: &str = "0123456789abcdef0123456789abcdef";

fn fixture(raw: &str) -> Value {
    serde_json::from_str(raw).unwrap()
}

/// One request the stand-in server got.
#[derive(Debug, Clone)]
struct Seen {
    line: String,
    raw_query: String,
    query: HashMap<String, String>,
    token: String,
    target: Option<String>,
    controller: Option<String>,
}

/// What the stand-in server does with what differs between tests.
#[derive(Clone, Copy)]
struct Answers {
    /// The answer to a command; `None` never comes.
    command: Option<(u16, &'static str)>,
    makes_tokens: bool,
}

/// The file with the token, gone with the test.
struct TokenFile(PathBuf);

impl Drop for TokenFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// A server with one player, which writes down what it is asked.
async fn server(answers: Answers) -> (Plex, Arc<Mutex<Vec<Seen>>>, TokenFile) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let notes = seen.clone();
    let app = axum::Router::new().fallback(move |method: Method, uri: Uri, headers: HeaderMap| {
        let notes = notes.clone();
        async move {
            let header = |name: &str| {
                let value = headers.get(name)?;
                Some(value.to_str().unwrap().to_owned())
            };
            let line = format!("{} {}", method, uri.path());
            let raw_query = uri.query().unwrap_or_default().to_owned();
            notes.lock().unwrap().push(Seen {
                line: line.clone(),
                query: url::form_urlencoded::parse(raw_query.as_bytes())
                    .into_owned()
                    .collect(),
                raw_query,
                token: header("x-plex-token").unwrap_or_default(),
                target: header("x-plex-target-client-identifier"),
                controller: header("x-plex-client-identifier"),
            });
            answer(&line, answers).await
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let token_file = std::env::temp_dir().join(format!("paapeos-plex-players-{}", address.port()));
    std::fs::write(&token_file, TOKEN).unwrap();
    let mut plex = Plex::new(
        Client::new(),
        &format!("http://{address}"),
        None,
        token_file.clone(),
    )
    .with_catalog_id("films")
    .with_players(Some("https://media.example.org"), None)
    .unwrap();
    plex.companion.patience = Duration::from_millis(300);
    (plex, seen, TokenFile(token_file))
}

async fn answer(line: &str, answers: Answers) -> Response {
    let body = match line {
        "GET /clients" => include_str!("../../tests/fixtures/plex/clients.json"),
        "GET /status/sessions" => include_str!("../../tests/fixtures/plex/sessions.json"),
        "GET /identity" => include_str!("../../tests/fixtures/plex/identity.json"),
        "GET /library/metadata/812" => {
            include_str!("../../tests/fixtures/plex/metadata-resume.json")
        }
        "POST /playQueues" => include_str!("../../tests/fixtures/plex/playqueue.json"),
        "POST /security/token" if answers.makes_tokens => {
            include_str!("../../tests/fixtures/plex/token.json")
        }
        "POST /security/token" => return StatusCode::FORBIDDEN.into_response(),
        "GET /player/playback/playMedia" => {
            let Some((status, body)) = answers.command else {
                return std::future::pending().await;
            };
            return (StatusCode::from_u16(status).unwrap(), body).into_response();
        }
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    ([("content-type", "application/json")], body).into_response()
}

fn accepts() -> Answers {
    Answers {
        // As a television answers: an element that is never closed.
        command: Some((
            200,
            "<?xml version=\"1.0\"?><Response code=\"200\" status=\"OK\">",
        )),
        makes_tokens: true,
    }
}

/// What a command that got `status` and `body` is told to be.
async fn outcome(command: Option<(u16, &'static str)>) -> ProviderError {
    let (plex, _, _token) = server(Answers {
        command,
        makes_tokens: true,
    })
    .await;
    plex.play_on("tv0living0room", "812", false)
        .await
        .unwrap_err()
}

#[test]
fn players_say_their_platform_and_whether_they_take_commands() {
    let players = parse_players(&fixture(include_str!(
        "../../tests/fixtures/plex/clients.json"
    )))
    .unwrap();
    let rows: Vec<_> = players
        .iter()
        .map(|p| (p.name.as_str(), p.platform.as_deref(), p.controllable))
        .collect();
    assert_eq!(
        rows,
        [
            ("Living room", Some("tizen"), true),
            ("Bedroom", Some("android-tv"), true),
            ("Telephone", Some("android"), true),
            ("HTPC", Some("desktop"), true), // listed twice by the server
            ("Kitchen", Some("webos"), false),
            ("Speakers", None, false), // the music player
        ]
    );
    assert_eq!(players[0].id, "tv0living0room");
    assert_eq!(players[0].product, "Plex for Samsung");
    for player in &players {
        if let Some(platform) = &player.platform {
            assert!(PLATFORMS.contains(&platform.as_str()));
        }
    }
}

#[test]
fn no_player_is_an_answer_and_another_body_is_not() {
    let none = json!({ "MediaContainer": { "size": 0 } });
    assert!(parse_players(&none).unwrap().is_empty());
    assert!(parse_players(&json!({ "error": "x" })).is_err());
    let odd = json!({ "MediaContainer": { "Server": [
        { "name": "no identifier" },
        { "name": "odd", "machineIdentifier": "a\r\nb" },
        { "machineIdentifier": "roku1", "product": "Plex for Roku" },
    ]}});
    let players = parse_players(&odd).unwrap();
    assert_eq!(players.len(), 1);
    assert_eq!(players[0].name, "roku1");
    assert_eq!(players[0].platform, None);
    assert!(!players[0].controllable);
}

#[tokio::test]
async fn a_title_starts_through_the_server_where_it_was_left() {
    let (plex, seen, _token) = server(accepts()).await;
    assert_eq!(plex.players().await.unwrap().len(), 6);
    seen.lock().unwrap().clear();

    plex.play_on("tv0living0room", "812", true).await.unwrap();
    let first = std::mem::take(&mut *seen.lock().unwrap());
    let lines: Vec<_> = first.iter().map(|one| one.line.as_str()).collect();
    assert_eq!(
        lines,
        [
            "GET /library/metadata/812",
            "GET /identity",
            "POST /playQueues",
            "POST /security/token",
            "GET /player/playback/playMedia",
        ]
    );
    for one in &first {
        assert_eq!(one.token, TOKEN);
        assert!(!one.raw_query.contains(TOKEN), "{one:?}");
    }
    assert!(first[..4].iter().all(|one| one.target.is_none()));

    let queue = &first[2];
    assert_eq!(queue.query["type"], "video");
    assert_eq!(
        queue.query["uri"],
        format!("server://{SERVER}/com.plexapp.plugins.library/library/metadata/812")
    );
    assert_eq!(queue.controller.as_deref(), Some("paapeos-films"));

    let command = &first[4];
    assert_eq!(command.target.as_deref(), Some("tv0living0room"));
    assert_eq!(command.controller.as_deref(), Some("paapeos-films"));
    for (key, value) in [
        ("type", "video"),
        ("providerIdentifier", "com.plexapp.plugins.library"),
        ("machineIdentifier", SERVER),
        ("protocol", "https"),
        ("address", "media.example.org"),
        ("port", "443"),
        ("key", "/library/metadata/812"),
        ("containerKey", "/playQueues/9631?window=100&own=1"),
        ("offset", "312000"),
        ("token", TEMPORARY),
    ] {
        assert_eq!(command.query[key], value, "{key}");
    }

    plex.play_on("tv0living0room", "812", false).await.unwrap();
    let again = seen.lock().unwrap().last().unwrap().clone();
    assert_eq!(again.query["offset"], "0");
    let number = |one: &Seen| one.query["commandID"].parse::<u64>().unwrap();
    assert!(number(&again) > number(command));
}

#[tokio::test]
async fn a_second_life_numbers_its_commands_above_the_first() {
    let mut last = 0;
    for life in 0..3 {
        let (plex, seen, _token) = server(accepts()).await;
        for _ in 0..2 {
            plex.play_on("tv0living0room", "812", true).await.unwrap();
            let sent = seen.lock().unwrap().last().unwrap().clone();
            let number: u64 = sent.query["commandID"].parse().unwrap();
            assert!(number > last, "life {life}: {number} after {last}");
            last = number;
        }
    }
    // Nothing else survives a restart, so the clock is where they start.
    assert!(last > 1_700_000_000_000, "{last}");
    // Faster than the clock, they still grow.
    let burst: Vec<u64> = (0..1000).map(|_| next_command()).collect();
    assert!(burst.windows(2).all(|two| two[0] < two[1]));
}

#[tokio::test]
async fn a_player_plays_a_title_only_when_a_session_says_so() {
    let (plex, seen, _token) = server(accepts()).await;
    for (player, item, plays) in [
        ("tv0living0room", "4311", true), // the episode itself
        ("tv0living0room", "4310", true), // its season
        ("tv0living0room", "4300", true), // its series
        ("tv0living0room", "812", false), // the film of another player
        ("b3f1c2d4e5a60718-com-plexapp-android", "812", true),
        ("b3f1c2d4e5a60718-com-plexapp-android", "4311", false),
        ("nobody", "812", false),
    ] {
        let found = plex.plays(player, item).await.unwrap();
        assert_eq!(found, plays, "{player} {item}");
    }
    let asked = seen.lock().unwrap()[0].clone();
    assert_eq!(asked.line, "GET /status/sessions");
    assert_eq!(asked.token, TOKEN);

    let none = json!({ "MediaContainer": { "size": 0 } });
    assert!(!parse_plays(&none, "tv0living0room", "812").unwrap());
    assert!(parse_plays(&json!({ "error": "x" }), "tv0living0room", "812").is_err());
}

#[tokio::test]
async fn a_server_that_makes_no_token_has_the_player_use_its_own() {
    let (plex, seen, _token) = server(Answers {
        makes_tokens: false,
        ..accepts()
    })
    .await;
    plex.play_on("tv0living0room", "812", true).await.unwrap();
    let command = seen.lock().unwrap().last().unwrap().clone();
    assert!(!command.query.contains_key("token"));
    assert!(!command.raw_query.contains(TOKEN));
}

#[tokio::test]
async fn a_player_that_refused_and_one_that_is_gone_read_differently() {
    for command in [
        (400, ""),
        (500, "<Response code=\"500\" status=\"No\"/>"),
        (200, "<Response code=\"500\" status=\"No\"/>"),
    ] {
        let error = outcome(Some(command)).await;
        assert!(matches!(error, ProviderError::Unsupported(_)), "{error:?}");
        assert!(error.message().contains("refused"), "{error:?}");
    }
    let closed = outcome(Some((404, ""))).await;
    assert!(
        matches!(closed, ProviderError::Unreachable(_)),
        "{closed:?}"
    );
    for command in [Some((504, "")), None] {
        let silent = outcome(command).await;
        assert!(matches!(silent, ProviderError::Timeout(_)), "{silent:?}");
        assert_eq!(silent.message(), closed.message());
    }
    assert!(closed.message().contains("does not answer"));
}

#[tokio::test]
async fn what_is_not_an_identifier_or_a_film_is_never_sent() {
    let (plex, seen, _token) = server(accepts()).await;
    for (player, item) in [
        ("", "812"),
        ("tv\r\nX-Plex-Token: x", "812"),
        ("tv/../x", "812"),
        ("tv0living0room", "../../identity"),
        ("tv0living0room", "812?x=1"),
    ] {
        let error = plex.play_on(player, item, true).await.unwrap_err();
        assert!(matches!(error, ProviderError::NotFound(_)), "{error:?}");
    }
    assert!(seen.lock().unwrap().is_empty());

    let entry = |kind: &str| json!({ "MediaContainer": { "Metadata": [{ "ratingKey": "5", "type": kind }] }});
    assert_eq!(parse_offset(&entry("movie"), "5").unwrap(), 0);
    assert!(parse_offset(&entry("movie"), "6").is_err());
    assert!(parse_offset(&entry("show"), "5").is_err());
    let odd = json!({ "MediaContainer": { "machineIdentifier": "a/../b" } });
    assert!(parse_identity(&odd).is_err());
    assert!(parse_queue(&json!({ "MediaContainer": {} })).is_err());
}

#[test]
fn the_address_a_player_is_given_is_the_servers_unless_told() {
    let reach = |url: &str| Reach::of(url).map(|r| (r.protocol, r.address, r.port));
    assert_eq!(
        reach("http://192.0.2.10:32400/"),
        Some(("http".into(), "192.0.2.10".into(), 32400))
    );
    assert_eq!(
        reach("https://media.example.org"),
        Some(("https".into(), "media.example.org".into(), 443))
    );
    for bad in [
        "ftp://media.example.org",
        "media.example.org:32400",
        "http://media.example.org/plex",
        "http://ana:x@media.example.org",
        "http://media.example.org/?X-Plex-Token=x",
    ] {
        assert_eq!(Reach::of(bad), None, "{bad}");
        let mut companion = Companion::new("http://192.0.2.10:32400");
        let error = companion.configure(Some(bad), None).unwrap_err();
        assert!(error.contains("options.player_url"), "{error}");
    }
}

#[test]
fn the_option_replaces_the_application_of_the_platforms_it_names() {
    let mut companion = Companion::new("http://192.0.2.10:32400");
    let id = |companion: &Companion, platform: &str| {
        let apps = companion.apps();
        let mut found = apps.iter().filter(|app| app.platform == platform);
        let id = found.next().map(|app| app.id.clone());
        assert!(found.next().is_none(), "{platform} twice");
        id
    };
    assert_eq!(id(&companion, "webos").as_deref(), Some("cdp-30"));
    assert_eq!(id(&companion, "desktop"), None);
    companion
        .configure(None, Some("tizen=Abc123.player, desktop=player.desktop"))
        .unwrap();
    assert_eq!(id(&companion, "tizen").as_deref(), Some("Abc123.player"));
    assert_eq!(id(&companion, "desktop").as_deref(), Some("player.desktop"));
    assert_eq!(id(&companion, "webos").as_deref(), Some("cdp-30"));
    for bad in [
        "",
        "tizen",
        "tizen=",
        "tizen=a b",
        "roku=1",
        "tizen=a,tizen=b",
        "tizen=a,",
    ] {
        let error = companion.configure(None, Some(bad)).unwrap_err();
        assert!(error.contains("options.player_apps"), "{bad}: {error}");
    }
}
