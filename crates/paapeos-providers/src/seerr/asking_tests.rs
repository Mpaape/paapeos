//! Choosing seasons, taking a request back and the date of a title, against a
//! stand-in that keeps what was sent to it.

use super::*;
use crate::fake::Fake;
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde_json::json;
use std::sync::{Arc, Mutex as SyncMutex};

/// What was written, and what the stand-in says of request 7.
struct Server {
    written: SyncMutex<Vec<String>>,
    seventh: SyncMutex<Value>,
}

/// A series whose first season is here, the second in part, the third asked
/// for, the fifth announced without episodes.
fn series() -> Value {
    let season = |number: u32, episodes: u32| {
        json!({ "id": number, "seasonNumber": number, "episodeCount": episodes,
            "airDate": format!("20{:02}-01-14", 20 + number), "name": "Season" })
    };
    json!({
        "id": 1399, "name": "A Series", "firstAirDate": "2021-01-14", "overview": "A road.",
        "posterPath": "/aSeriesPoster.jpg",
        "nextEpisodeToAir": { "airDate": "2027-01-14", "episodeNumber": 1, "seasonNumber": 7 },
        "externalIds": { "imdbId": "tt0944947", "tvdbId": 121_361 },
        "seasons": [season(0, 5), season(1, 10), season(2, 10), season(3, 8), season(4, 8),
            season(5, 0), season(6, 8), season(7, 6)],
        "mediaInfo": {
            "status": 4,
            "seasons": [{ "seasonNumber": 1, "status": 5 }, { "seasonNumber": 2, "status": 4 },
                { "seasonNumber": 6, "status": 1 }],
            "requests": [
                { "id": 5, "status": 1, "is4k": false, "seasons": [{ "seasonNumber": 3, "status": 1 }] },
                { "id": 6, "status": 3, "is4k": false, "seasons": [{ "seasonNumber": 4, "status": 3 }] },
            ],
        },
    })
}

async fn serve(State(server): State<Arc<Server>>, request: Request) -> Response {
    assert_eq!(request.headers()["x-api-key"], "example-key");
    let (verb, path) = (request.method().clone(), request.uri().path().to_owned());
    let body = axum::body::to_bytes(request.into_body(), 10_000)
        .await
        .unwrap();
    let mut written = |line: String| server.written.lock().unwrap().push(line);
    let answer = match (verb.as_str(), path.as_str()) {
        ("GET", "/api/v1/tv/1399") => series(),
        ("GET", "/api/v1/movie/603") => {
            json!({ "id": 603, "title": "A Film", "imdbId": "tt0133093",
            "releaseDate": "2027-03-30T00:00:00.000Z", "mediaInfo": null })
        }
        ("POST", "/api/v1/request") => {
            written(String::from_utf8(body.to_vec()).unwrap());
            json!({ "id": 7, "status": 2 })
        }
        ("GET", "/api/v1/request/7") => server.seventh.lock().unwrap().clone(),
        ("DELETE", _) => {
            written(format!("DELETE {path}"));
            return StatusCode::NO_CONTENT.into_response();
        }
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    axum::Json(answer).into_response()
}

async fn stand_in() -> (Seerr, Arc<Server>, Fake) {
    let server = Arc::new(Server {
        written: SyncMutex::default(),
        seventh: SyncMutex::new(Value::Null),
    });
    let app = axum::Router::new()
        .fallback(serve)
        .with_state(server.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    let files = Fake::start(Vec::new()).await;
    let seerr = Seerr::new(Client::new(), &url, None, files.token("example-key"));
    (seerr, server, files)
}

fn written(server: &Server) -> Vec<String> {
    std::mem::take(&mut *server.written.lock().unwrap())
}

#[tokio::test]
async fn a_title_says_its_seasons_its_ids_and_its_date() {
    let (seerr, _, _files) = stand_in().await;
    let found = seerr.wanted_title(Kind::Tv, 1399).await.unwrap();
    let seasons: Vec<_> = found.seasons.iter().map(|s| (s.number, s.state)).collect();
    // Neither the specials nor a season without episodes.
    assert_eq!(
        seasons,
        [
            (1, Availability::Available),
            (2, Availability::Partial),
            (3, Availability::Requested),
            (4, Availability::Missing),
            (6, Availability::Missing),
            (7, Availability::Missing),
        ]
    );
    assert_eq!(found.seasons[0].episodes, Some(10));
    assert_eq!(found.seasons[3].date.as_deref(), Some("2024-01-14"));
    assert_eq!(found.date.as_deref(), Some("2027-01-14"));
    assert_eq!(found.tvdb, Some(121_361));
    assert_eq!(found.imdb.as_deref(), Some("tt0944947"));
    assert_eq!(found.state, Availability::Partial);

    let film = seerr.wanted_title(Kind::Movie, 603).await.unwrap();
    assert_eq!(film.date.as_deref(), Some("2027-03-30"));
    assert_eq!(film.imdb.as_deref(), Some("tt0133093"));
    assert!(film.seasons.is_empty());
    let nobody = seerr.wanted_title(Kind::Movie, 1).await;
    assert!(matches!(nobody, Err(ProviderError::NotFound(_))));
}

#[tokio::test]
async fn only_the_missing_seasons_chosen_are_asked_for() {
    let (seerr, server, _files) = stand_in().await;
    let ask = |seasons: &'static [u32]| seerr.request_title_as(Kind::Tv, 1399, Some(seasons));
    let asked = ask(&[4, 6]).await.unwrap();
    assert_eq!(asked.state, Availability::Requested);
    assert_eq!(asked.request.as_deref(), Some("7"));
    let sent: Value = serde_json::from_str(&written(&server)[0]).unwrap();
    assert_eq!(
        sent,
        json!({ "mediaType": "tv", "mediaId": 1399, "seasons": [4, 6] })
    );

    // One that is here goes, and with none left nothing is sent.
    ask(&[1, 4]).await.unwrap();
    let sent: Value = serde_json::from_str(&written(&server)[0]).unwrap();
    assert_eq!(sent["seasons"], json!([4]));
    for (seasons, state) in [
        (&[1][..], Availability::Available),
        (&[1, 2], Availability::Partial),
        (&[1, 3], Availability::Requested),
    ] {
        let asked = ask(seasons).await.unwrap();
        assert_eq!((asked.state, asked.request), (state, None));
    }
    assert!(matches!(ask(&[9]).await, Err(ProviderError::NotFound(_))));
    // With no word of seasons, a series the house has part of is left as is.
    let all = seerr.request_title_as(Kind::Tv, 1399, None).await.unwrap();
    assert_eq!((all.state, all.request), (Availability::Partial, None));
    assert!(written(&server).is_empty());
}

#[tokio::test]
async fn a_request_is_taken_back_until_something_of_it_arrives() {
    let (seerr, server, _files) = stand_in().await;
    let request = |status: u64, media: u64, held: Value| {
        json!({ "id": 7, "type": "tv", "status": status, "is4k": false,
            "seasons": [{ "seasonNumber": 2, "status": 2 }],
            "media": { "tmdbId": 1399, "status": media, "seasons": held } })
    };
    for (seventh, end) in [
        (request(1, 2, json!([])), Withdrawn::Done),
        (request(2, 3, json!([])), Withdrawn::Done),
        // Another season is here, not the one asked for.
        (
            request(2, 4, json!([{ "seasonNumber": 1, "status": 5 }])),
            Withdrawn::Done,
        ),
        (
            request(2, 4, json!([{ "seasonNumber": 2, "status": 4 }])),
            Withdrawn::Finished,
        ),
        (request(5, 4, json!([])), Withdrawn::Finished),
        (request(3, 1, json!([])), Withdrawn::Finished),
    ] {
        *server.seventh.lock().unwrap() = seventh.clone();
        assert_eq!(seerr.withdraw("7").await, Ok(end), "{seventh}");
        let sent = written(&server);
        if end == Withdrawn::Done {
            assert_eq!(sent, ["DELETE /api/v1/request/7"]);
        } else {
            assert!(sent.is_empty(), "{sent:?}");
        }
    }
    for unknown in ["8", "7/../1", "", "x"] {
        let refused = seerr.withdraw(unknown).await;
        assert!(
            matches!(refused, Err(ProviderError::NotFound(_))),
            "{unknown}: {refused:?}"
        );
    }
    assert!(written(&server).is_empty());
}

#[test]
fn which_seasons_arrived_says_where_a_request_is() {
    let held = [(1, 5), (2, 4), (3, 3)];
    for (asked, state) in [
        (&[1][..], Progress::Available),
        (&[1, 2], Progress::Partial),
        (&[2], Progress::Partial),
        (&[3], Progress::Approved),
        (&[4], Progress::Approved),
        (&[], Progress::Partial),
    ] {
        assert_eq!(arrived(asked, &held), state, "{asked:?}");
    }
    // Nothing is known of the seasons: what the server said of it all stays.
    assert_eq!(arrived(&[1], &[]), Progress::Partial);
}
