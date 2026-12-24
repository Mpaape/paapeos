//! Titles in progress and libraries of a Kavita reading server.
//!
//! Written from Kavita's official API description, version 0.9.1.35
//! (`openapi.json` in <https://github.com/Kareadita/Kavita>), and tried
//! against Kavita 0.9.2 (`.github/live/personal/kavita.sh`):
//!
//! - Authentication: the document's `AuthKey` scheme, the user's auth key
//!   in the `x-api-key` header. A server that refuses it (one older than
//!   that scheme) is asked `POST /api/Plugin/authenticate?apiKey=&pluginName=`,
//!   whose `UserDto.token` is then sent as `Authorization: Bearer`.
//! - `GET /api/Library/libraries`: `LibraryDto[]` with `name` and `type`
//!   (`LibraryType`: 0 manga, 1 and 5 comics, 2 books, 3 images, 4 light
//!   novels).
//! - `POST /api/Series/on-deck?PageNumber=1&PageSize=N&libraryId=0`:
//!   `SeriesDto[]`, the series with progress, with `name`, `pages`,
//!   `pagesRead`, `libraryName` and `latestReadDate`.

use crate::http::{base, json_capped, secret, status_error};
use async_trait::async_trait;
use paapeos_core::personal::reading::{Library, Reading, Shelf, ShelfKind};
use paapeos_core::ports::{ProviderError, ProviderResult, ReadingProvider};
use reqwest::{Client, Method};
use serde_json::Value;
use std::path::PathBuf;

/// The adapter's name, in errors.
const NAME: &str = "kavita";
/// Titles in progress read.
const ON_DECK: &str = "20";
/// The longest answer read.
const ANSWER_MAX: usize = 4 * 1024 * 1024;

/// How a request proves who it is for.
enum Credential {
    /// The auth key, as the `x-api-key` header.
    Key(String),
    /// A token from `/api/Plugin/authenticate`, as `Authorization: Bearer`.
    Bearer(String),
}

/// A Kavita server.
pub struct Kavita {
    client: Client,
    url: String,
    name: String,
    key_file: PathBuf,
}

impl Kavita {
    /// A server at `url`, asked with the auth key in `key_file`.
    pub fn new(client: Client, url: &str, name: Option<&str>, key_file: PathBuf) -> Kavita {
        Kavita {
            client,
            url: base(url),
            name: name.unwrap_or("Library").to_string(),
            key_file,
        }
    }

    async fn call(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
        credential: &Credential,
    ) -> ProviderResult<Value> {
        let post = method == Method::POST;
        let mut request = self
            .client
            .request(method, format!("{}{path}", self.url))
            .query(query)
            .header("Accept", "application/json");
        if post {
            request = request.body("");
        }
        let request = match credential {
            Credential::Key(key) => request.header("x-api-key", key),
            Credential::Bearer(token) => request.bearer_auth(token),
        };
        json_capped(request, NAME, ANSWER_MAX).await
    }

    /// A token for a server that does not take the key as a header.
    async fn plugin_token(&self, key: &str) -> ProviderResult<String> {
        let request = self
            .client
            .post(format!("{}/api/Plugin/authenticate", self.url))
            .query(&[("apiKey", key), ("pluginName", "paapeOS")])
            .header("Accept", "application/json")
            .body("");
        let body = json_capped(request, NAME, ANSWER_MAX).await?;
        body.get("token")
            .and_then(Value::as_str)
            .filter(|token| !token.is_empty())
            .map(str::to_string)
            .ok_or_else(|| status_error(NAME, 401))
    }
}

#[async_trait]
impl ReadingProvider for Kavita {
    fn name(&self) -> String {
        self.name.clone()
    }

    async fn library(&self) -> ProviderResult<Library> {
        // Read on every call, so a rotated key is picked up.
        let key = secret(&self.key_file, "auth key").await?;
        let mut credential = Credential::Key(key.clone());
        let libraries = match self
            .call(Method::GET, "/api/Library/libraries", &[], &credential)
            .await
        {
            Err(ProviderError::Unauthorized(_)) => {
                credential = Credential::Bearer(self.plugin_token(&key).await?);
                self.call(Method::GET, "/api/Library/libraries", &[], &credential)
                    .await?
            }
            other => other?,
        };
        let on_deck = self
            .call(
                Method::POST,
                "/api/Series/on-deck",
                &[
                    ("PageNumber", "1"),
                    ("PageSize", ON_DECK),
                    ("libraryId", "0"),
                ],
                &credential,
            )
            .await?;
        Ok(Library {
            reading: parse_on_deck(&on_deck)?,
            shelves: parse_libraries(&libraries)?,
        })
    }
}

fn list<'a>(body: &'a Value, what: &str) -> ProviderResult<&'a Vec<Value>> {
    body.as_array().ok_or_else(|| {
        ProviderError::Invalid(format!("{NAME}: unexpected response, no {what} list"))
    })
}

/// The libraries of `GET /api/Library/libraries`.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when the answer is not a list.
pub fn parse_libraries(body: &Value) -> ProviderResult<Vec<Shelf>> {
    Ok(list(body, "library")?
        .iter()
        .filter_map(|library| {
            Some(Shelf {
                name: library.get("name")?.as_str()?.chars().take(120).collect(),
                kind: match library.get("type").and_then(Value::as_i64) {
                    Some(0) => ShelfKind::Manga,
                    Some(1 | 5) => ShelfKind::Comics,
                    Some(2) => ShelfKind::Books,
                    Some(3) => ShelfKind::Images,
                    Some(4) => ShelfKind::LightNovels,
                    _ => ShelfKind::Unknown,
                },
            })
        })
        .collect())
}

/// The titles of `POST /api/Series/on-deck`, most recently read first.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when the answer is not a list.
pub fn parse_on_deck(body: &Value) -> ProviderResult<Vec<Reading>> {
    let text = |series: &Value, key: &str| {
        series
            .get(key)
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .map(|text| text.chars().take(120).collect::<String>())
    };
    let mut reading: Vec<Reading> = list(body, "series")?
        .iter()
        .filter_map(|series| {
            Some(Reading {
                name: text(series, "name")?,
                library: text(series, "libraryName"),
                pages_read: series.get("pagesRead").and_then(Value::as_u64).unwrap_or(0),
                pages: series.get("pages").and_then(Value::as_u64).unwrap_or(0),
                last_read: text(series, "latestReadDate").filter(|date| !date.starts_with("0001")),
            })
        })
        .collect();
    reading.sort_by(|a, b| b.last_read.cmp(&a.last_read));
    Ok(reading)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::Query;
    use axum::http::{HeaderMap, StatusCode};
    use axum::response::IntoResponse;
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    fn fixture(name: &str) -> Value {
        let path = format!(
            "{}/tests/fixtures/kavita/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        );
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap()
    }

    #[test]
    fn titles_in_progress_and_libraries_are_read() {
        let reading = parse_on_deck(&fixture("on-deck")).unwrap();
        assert_eq!(reading.len(), 2);
        assert_eq!(reading[0].name, "The Example Saga");
        assert_eq!(reading[0].percent(), Some(40));
        assert_eq!(reading[0].library.as_deref(), Some("Books"));
        assert_eq!(reading[1].last_read, None, "Kavita's empty date");
        let shelves = parse_libraries(&fixture("libraries")).unwrap();
        assert_eq!(shelves.len(), 3);
        assert_eq!(shelves[0].kind, ShelfKind::Books);
        assert_eq!(shelves[1].kind, ShelfKind::Manga);
        assert_eq!(shelves[2].kind, ShelfKind::Comics);
        assert!(parse_on_deck(&serde_json::json!({"title": "x"})).is_err());
        assert!(parse_libraries(&serde_json::json!({})).is_err());
    }

    /// A Kavita server; `header` says whether it takes the key as
    /// `x-api-key` (0.9.1 and later) or only through the plugin token.
    async fn fake(header: bool) -> (String, Arc<Mutex<Vec<String>>>) {
        let asked: Arc<Mutex<Vec<String>>> = Arc::default();
        let allowed = move |headers: &HeaderMap| {
            let key = headers.get("x-api-key").and_then(|v| v.to_str().ok());
            let bearer = headers.get("authorization").and_then(|v| v.to_str().ok());
            (header && key == Some("key-123")) || bearer == Some("Bearer jwt-1")
        };
        let (log1, log2, log3) = (asked.clone(), asked.clone(), asked.clone());
        let app = Router::new()
            .route(
                "/api/Library/libraries",
                get(move |headers: HeaderMap| {
                    let log = log1.clone();
                    async move {
                        log.lock().unwrap().push("libraries".into());
                        if allowed(&headers) {
                            Json(fixture("libraries")).into_response()
                        } else {
                            StatusCode::UNAUTHORIZED.into_response()
                        }
                    }
                }),
            )
            .route(
                "/api/Series/on-deck",
                post(
                    move |Query(query): Query<HashMap<String, String>>, headers: HeaderMap| {
                        let log = log2.clone();
                        async move {
                            log.lock().unwrap().push(format!(
                                "on-deck {:?}",
                                query.get("PageSize").map(String::as_str)
                            ));
                            if allowed(&headers) {
                                Json(fixture("on-deck")).into_response()
                            } else {
                                StatusCode::UNAUTHORIZED.into_response()
                            }
                        }
                    },
                ),
            )
            .route(
                "/api/Plugin/authenticate",
                post(move |Query(query): Query<HashMap<String, String>>| {
                    let log = log3.clone();
                    async move {
                        log.lock().unwrap().push("authenticate".into());
                        if query.get("apiKey").map(String::as_str) == Some("key-123") {
                            Json(serde_json::json!({"username": "reader", "token": "jwt-1"}))
                                .into_response()
                        } else {
                            StatusCode::UNAUTHORIZED.into_response()
                        }
                    }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (format!("http://{address}"), asked)
    }

    fn key_file(files: &tempfile::TempDir, tag: &str, key: &str) -> PathBuf {
        let dir = files
            .path()
            .join(format!("paapeos-kavita-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("key"), key).unwrap();
        dir.join("key")
    }

    #[tokio::test]
    async fn the_key_goes_in_its_header() {
        let files = tempfile::TempDir::with_prefix("paapeos-kavita-").unwrap();
        let (url, asked) = fake(true).await;
        let kavita = Kavita::new(
            Client::new(),
            &url,
            None,
            key_file(&files, "header", "key-123"),
        );
        let library = kavita.library().await.unwrap();
        assert_eq!(library.reading.len(), 2);
        assert_eq!(
            asked.lock().unwrap().clone(),
            ["libraries", "on-deck Some(\"20\")"]
        );
    }

    #[tokio::test]
    async fn an_older_server_gets_the_plugin_token() {
        let files = tempfile::TempDir::with_prefix("paapeos-kavita-").unwrap();
        let (url, asked) = fake(false).await;
        let kavita = Kavita::new(
            Client::new(),
            &url,
            None,
            key_file(&files, "plugin", "key-123"),
        );
        let library = kavita.library().await.unwrap();
        assert_eq!(library.shelves.len(), 3);
        assert_eq!(
            asked.lock().unwrap().clone(),
            [
                "libraries",
                "authenticate",
                "libraries",
                "on-deck Some(\"20\")"
            ]
        );
        let (url, _) = fake(false).await;
        let wrong = Kavita::new(Client::new(), &url, None, key_file(&files, "wrong", "nope"));
        let error = wrong.library().await.unwrap_err();
        assert!(matches!(error, ProviderError::Unauthorized(_)), "{error}");
        assert!(!error.to_string().contains("nope"), "{error}");
    }

    #[tokio::test]
    async fn failures_are_typed() {
        let routes = || {
            vec![
                (
                    "GET /api/Library/libraries",
                    crate::fake::Reply::fixture("kavita", "libraries.json"),
                ),
                (
                    "POST /api/Series/on-deck",
                    crate::fake::Reply::fixture("kavita", "on-deck.json"),
                ),
            ]
        };
        crate::fake::check_failures(routes, 1, ANSWER_MAX, |client, url, key| async move {
            Kavita::new(client, &url, None, key).library().await
        })
        .await;
    }
}
