//! The adapter of the guide against a fake reader that speaks the Miniflux
//! API with the fixtures of step 6: the token travels as `X-Auth-Token`,
//! the two answers are joined, and a refused token is an error, not an
//! empty list.

use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::get;
use axum::Router;
use paapeos_core::ports::{FeedProvider, ProviderError};
use paapeos_example_rss_reader::rss_reader::RssReader;
use std::path::PathBuf;

const TOKEN: &str = "miniflux-token-0123456789";

fn fixture(name: &str) -> String {
    std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join(format!("tests/fixtures/rss-reader/{name}.json")),
    )
    .unwrap()
}

async fn answer(headers: HeaderMap, name: &'static str) -> axum::response::Response {
    if headers
        .get("x-auth-token")
        .and_then(|value| value.to_str().ok())
        != Some(TOKEN)
    {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    ([("content-type", "application/json")], fixture(name)).into_response()
}

async fn reader() -> String {
    let app = Router::new()
        .route(
            "/v1/feeds/counters",
            get(|headers| answer(headers, "counters")),
        )
        .route("/v1/feeds", get(|headers| answer(headers, "feeds")));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{address}/")
}

fn token_file(name: &str, token: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("paapeos-rss-{name}-{}", std::process::id()));
    std::fs::write(&path, format!("{token}\n")).unwrap();
    path
}

#[tokio::test]
async fn the_unread_feeds_come_from_the_reader() {
    let url = reader().await;
    let file = token_file("good", TOKEN);
    let reader = RssReader::new(reqwest::Client::new(), &url, Some("News"), file.clone());
    assert_eq!(reader.name(), "News");
    let feeds = reader.feeds().await.unwrap();
    assert_eq!(feeds.unread, 15);
    assert_eq!(feeds.items[0].title, "Release notes");
    assert_eq!(feeds.items.len(), 2);
    std::fs::remove_file(file).unwrap();
}

#[tokio::test]
async fn a_refused_token_is_an_error() {
    let url = reader().await;
    let file = token_file("bad", "wrong-token");
    let reader = RssReader::new(reqwest::Client::new(), &url, None, file.clone());
    assert!(matches!(
        reader.feeds().await,
        Err(ProviderError::Unauthorized(_))
    ));
    std::fs::remove_file(file).unwrap();
}
