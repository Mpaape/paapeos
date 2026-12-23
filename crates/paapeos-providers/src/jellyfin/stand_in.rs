//! A stand-in for a Jellyfin server: it answers from the fixtures and writes
//! down what it is asked.

use super::Jellyfin;
use crate::fake::Fake;
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use reqwest::Client;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

pub(super) const KEY: &str = "example-key";
pub(super) const ANA: &str = "a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0";
pub(super) const FILMS: &str = "0123456789abcdef0123456789abcdef";
pub(super) const SHOWS: &str = "fedcba9876543210fedcba9876543210";
pub(super) const FILM: &str = "00000000000000000000000000000603";
pub(super) const SERIES: &str = "00000000000000000000000000000800";
pub(super) const SEASON_ONE: &str = "00000000000000000000000000000801";
pub(super) const SEASON: &str = "00000000000000000000000000000802";
pub(super) const EPISODE: &str = "00000000000000000000000000000822";
pub(super) const TELEVISION: &str = "00000000000000000000000000000d01";
pub(super) const TELEPHONE: &str = "00000000000000000000000000000d03";

/// One request the server got.
#[derive(Debug, Clone)]
pub(super) struct Seen {
    pub line: String,
    pub query: HashMap<String, String>,
}

/// The adapter, what its server was asked, and the files it reads.
pub(super) struct StandIn {
    pub media: Jellyfin,
    seen: Arc<Mutex<Vec<Seen>>>,
    _files: Fake,
}

impl StandIn {
    /// What was asked since the last time, but for who the user is.
    pub(super) fn seen(&self) -> Vec<Seen> {
        let mut seen = std::mem::take(&mut *self.seen.lock().unwrap());
        seen.retain(|one| one.line != "GET /Users");
        seen
    }

    /// The one request for `line` since the last time.
    pub(super) fn asked(&self, line: &str) -> Seen {
        let mut seen = self.seen();
        seen.retain(|one| one.line == line);
        assert_eq!(seen.len(), 1, "{line}: {seen:?}");
        seen.remove(0)
    }
}

/// A server where `user` is the option and commands answer `command`.
pub(super) async fn stand_in(user: Option<&str>, command: u16) -> StandIn {
    let seen: Arc<Mutex<Vec<Seen>>> = Arc::default();
    let notes = seen.clone();
    let app = axum::Router::new().fallback(move |method: Method, uri: Uri, headers: HeaderMap| {
        let raw = uri.query().unwrap_or_default().to_owned();
        let one = Seen {
            line: format!("{method} {}", uri.path()),
            query: url::form_urlencoded::parse(raw.as_bytes())
                .into_owned()
                .collect(),
        };
        notes.lock().unwrap().push(one.clone());
        let sent = headers.get("authorization").and_then(|v| v.to_str().ok());
        let known = sent == Some(&format!("MediaBrowser Token=\"{KEY}\"")) && !raw.contains(KEY);
        async move {
            if known {
                answer(&one, command)
            } else {
                StatusCode::UNAUTHORIZED.into_response()
            }
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    let files = Fake::start(Vec::new()).await;
    let media = Jellyfin::new(Client::new(), &url, None, files.token(KEY))
        .with_catalog("films", user)
        .with_player_apps(None)
        .unwrap();
    StandIn {
        media,
        seen,
        _files: files,
    }
}

macro_rules! fixture {
    ($name:literal) => {
        include_str!(concat!("../../tests/fixtures/jellyfin/", $name, ".json"))
    };
}
pub(super) use fixture;

fn answer(asked: &Seen, command: u16) -> Response {
    let query = |name: &str| asked.query.get(name).map(String::as_str);
    let (method, path) = asked.line.split_once(' ').unwrap();
    let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    let of_ana = query("userId") == Some(ANA);
    let body = match (method, parts.as_slice()) {
        ("GET", ["Users"]) => fixture!("users"),
        ("GET", ["Sessions"]) => fixture!("players"),
        ("POST", ["Sessions", _, "Playing"]) => {
            return StatusCode::from_u16(command).unwrap().into_response()
        }
        ("GET", ["Items", _, "Images", _]) => {
            return ([("content-type", "image/jpeg")], "jpeg").into_response()
        }
        // The rest is somebody's.
        _ if !of_ana => return StatusCode::FORBIDDEN.into_response(),
        (_, ["UserViews"]) => fixture!("views"),
        (_, ["UserItems", "Resume"]) => fixture!("resume"),
        (_, ["Items", "Latest"]) => fixture!("latest"),
        (_, ["Shows", "NextUp"]) if query("seriesId") == Some(SERIES) => fixture!("nextup"),
        (_, ["Shows", "NextUp"]) => fixture!("nextup-all"),
        (_, ["Shows", id, "Seasons"]) if *id == SERIES => fixture!("seasons"),
        (_, ["Shows", id, "Episodes"]) if *id == SERIES => match query("seasonId") {
            Some(SEASON_ONE) => fixture!("episodes-one"),
            _ => fixture!("episodes"),
        },
        (_, ["Items"]) if query("ids").is_some() => fixture!("series-ids"),
        (_, ["Items"]) if query("searchTerm").is_some() => match query("includeItemTypes") {
            Some("Movie") => fixture!("found-films"),
            Some("Series") => fixture!("found-series"),
            _ => fixture!("search"),
        },
        (_, ["Items"]) if query("parentId") == Some(FILMS) => fixture!("films"),
        (_, ["Items"]) if query("includeItemTypes") == Some("Episode") => fixture!("episodes"),
        (_, ["Items"]) => fixture!("series-ids"),
        (_, ["Items", _, "Ancestors"]) => fixture!("ancestors"),
        (_, ["Items", id]) => match *id {
            FILM => fixture!("film"),
            SERIES => fixture!("series"),
            SEASON_ONE => fixture!("season-one"),
            SEASON => fixture!("season"),
            EPISODE => fixture!("episode"),
            _ => return StatusCode::NOT_FOUND.into_response(),
        },
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    ([("content-type", "application/json")], body).into_response()
}
