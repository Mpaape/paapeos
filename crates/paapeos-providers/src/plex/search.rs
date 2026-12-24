//! Films and series of a Plex server by name.
//!
//! Each film and series library is listed with a `title` filter, which the
//! server's reference (<https://developer.plex.tv/pms/>, "Media Queries")
//! defines as *contains* for a text field, with a comma between values meaning
//! *or*. The listing is the one a library's titles come from, so each item
//! carries its ids (`includeGuids`); `/hubs/search` promises none.

use super::{list, numeric_id, parse_sections, titles::title, Plex};
use futures::future::try_join_all;
use paapeos_core::media_catalog::{Title, TitleKind};
use paapeos_core::ports::ProviderResult;

impl Plex {
    /// At most `limit` films and series whose name holds `query`, the
    /// libraries taking turns so that none fills the answer alone.
    pub(super) async fn search(&self, query: &str, limit: usize) -> ProviderResult<Vec<Title>> {
        let Some(text) = filter(query) else {
            return Ok(Vec::new());
        };
        let size = limit.to_string();
        let sections = parse_sections(&self.get("/library/sections", &[]).await?)?;
        let found = try_join_all(
            sections
                .into_iter()
                .filter(|(id, _, kind)| numeric_id(id) && matches!(kind.as_str(), "movie" | "show"))
                .map(|(section, _, kind)| {
                    let size = &size;
                    async move {
                        let (kind, wanted) = if kind == "show" {
                            ("2", TitleKind::Series)
                        } else {
                            ("1", TitleKind::Film)
                        };
                        let body = self
                            .get(
                                &format!("/library/sections/{section}/all"),
                                &[
                                    ("type", kind),
                                    ("title", text),
                                    ("includeGuids", "1"),
                                    ("X-Plex-Container-Start", "0"),
                                    ("X-Plex-Container-Size", size),
                                ],
                            )
                            .await?;
                        ProviderResult::Ok(
                            list(&body, "Metadata")?
                                .iter()
                                .filter_map(|entry| title(entry, Some(&section)))
                                .filter(|found| found.kind == wanted)
                                .collect::<Vec<_>>(),
                        )
                    }
                }),
        )
        .await?;
        Ok(in_turns(found, limit))
    }
}

/// What the `title` filter is given: the longest part of the query without a
/// comma, which would ask for either side of it, and without a leading `=`,
/// which would ask for the whole name.
pub(super) fn filter(query: &str) -> Option<&str> {
    query
        .split(',')
        .map(|part| part.trim().trim_start_matches('=').trim_start())
        .max_by_key(|part| part.chars().count())
        .filter(|part| !part.is_empty())
}

/// The first of each list, then the second of each, up to `limit`.
fn in_turns(lists: Vec<Vec<Title>>, limit: usize) -> Vec<Title> {
    let mut lists: Vec<_> = lists.into_iter().map(Vec::into_iter).collect();
    let mut all = Vec::new();
    while all.len() < limit {
        let before = all.len();
        all.extend(lists.iter_mut().filter_map(Iterator::next));
        if all.len() == before {
            break;
        }
    }
    all.truncate(limit);
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::{Path, RawQuery};
    use axum::routing::get;
    use paapeos_core::ports::MediaProvider;
    use reqwest::Client;
    use serde_json::{json, Value};

    fn fixture(name: &str) -> Value {
        let path = format!(
            "{}/tests/fixtures/plex/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        );
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap()
    }

    #[test]
    fn a_comma_or_a_leading_sign_does_not_change_what_is_asked() {
        assert_eq!(filter("A Film"), Some("A Film"));
        assert_eq!(filter("Here, There and Away"), Some("There and Away"));
        assert_eq!(filter("= A Film"), Some("A Film"));
        assert_eq!(filter(" , "), None);
    }

    #[tokio::test]
    async fn films_and_series_are_searched_by_name_in_each_library() {
        let app = axum::Router::new()
            .route(
                "/library/sections",
                get(|| async {
                    axum::Json(json!({"MediaContainer":{"Directory":[
                        {"key":"1","title":"Films","type":"movie"},
                        {"key":"2","title":"Series","type":"show"},
                        {"key":"9","title":"Music","type":"artist"}
                    ]}}))
                }),
            )
            .route(
                "/library/sections/{key}/all",
                get(
                    |Path(key): Path<String>, RawQuery(query): RawQuery| async move {
                        let query = query.unwrap_or_default();
                        assert!(query.contains("title=A+%26+b"), "{query}");
                        assert!(query.contains("includeGuids=1"), "{query}");
                        let (kind, name) = match key.as_str() {
                            "1" => ("type=1&", "search"),
                            "2" => ("type=2&", "series-all"),
                            other => panic!("section {other} was searched"),
                        };
                        assert!(query.contains(kind), "{query}");
                        axum::Json(fixture(name))
                    },
                ),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let token_file =
            std::env::temp_dir().join(format!("paapeos-plex-search-{}", std::process::id()));
        std::fs::write(&token_file, "fixture-plex-token").unwrap();
        let plex = Plex::new(
            Client::new(),
            &format!("http://{address}"),
            None,
            token_file.clone(),
        );
        let found = plex.catalog_search("A & b", 3).await.unwrap();
        // The libraries take turns, and music is never asked.
        let ids: Vec<_> = found.iter().map(|one| one.id.as_str()).collect();
        assert_eq!(ids, ["123", "800", "124"]);
        assert_eq!(
            (
                found[0].kind,
                found[0].ids.tmdb,
                found[0].library.as_deref()
            ),
            (TitleKind::Film, Some(603), Some("1"))
        );
        assert_eq!(found[1].kind, TitleKind::Series);
        server.abort();
        std::fs::remove_file(token_file).unwrap();
    }
}
