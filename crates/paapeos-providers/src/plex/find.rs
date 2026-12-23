//! Finding a title on a Plex server by what other services call it. The
//! server documents no filter by another service's id, so the title is
//! searched and only an item whose own ids (`Guid`, asked with
//! `includeGuids`) hold the one asked for is accepted.

use super::{list, numeric_id, parse_sections, search::filter, Plex};
use crate::http::text;
use paapeos_core::ports::ProviderResult;
use serde_json::Value;

/// Items of one library looked at for one title.
const FOUND: &str = "100";

impl Plex {
    /// The rating key of the series with this `tvdb` id, or else of the film
    /// with this `tmdb` id.
    pub(super) async fn find(
        &self,
        title: &str,
        tmdb: Option<u64>,
        tvdb: Option<u64>,
    ) -> ProviderResult<Option<String>> {
        let (section_kind, kind, guid) = match (tvdb, tmdb) {
            (Some(id), _) => ("show", "2", format!("tvdb://{id}")),
            (None, Some(id)) => ("movie", "1", format!("tmdb://{id}")),
            (None, None) => return Ok(None),
        };
        // A comma in the filter means "or": the search is for a part of the
        // name, and the id then says which item it is.
        let Some(title) = filter(title) else {
            return Ok(None);
        };
        let sections = parse_sections(&self.get("/library/sections", &[]).await?)?;
        for (section, _, _) in sections
            .iter()
            .filter(|(id, _, found)| numeric_id(id) && found == section_kind)
        {
            let body = self
                .get(
                    &format!("/library/sections/{section}/all"),
                    &[
                        ("type", kind),
                        ("title", title),
                        ("includeGuids", "1"),
                        ("X-Plex-Container-Start", "0"),
                        ("X-Plex-Container-Size", FOUND),
                    ],
                )
                .await?;
            if let Some(item) = with_guid(&body, &guid)? {
                return Ok(Some(item));
            }
        }
        Ok(None)
    }
}

/// The rating key of the item of a listing whose ids hold `guid`.
fn with_guid(body: &Value, guid: &str) -> ProviderResult<Option<String>> {
    Ok(list(body, "Metadata")?
        .iter()
        .filter(|item| {
            item["Guid"]
                .as_array()
                .is_some_and(|ids| ids.iter().any(|id| id["id"].as_str() == Some(guid)))
        })
        .find_map(|item| text(item, "/ratingKey").filter(|id| numeric_id(id))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::{Path, RawQuery};
    use axum::routing::get;
    use paapeos_core::ports::MediaProvider;
    use reqwest::Client;
    use serde_json::json;

    fn fixture(name: &str) -> Value {
        let path = format!(
            "{}/tests/fixtures/plex/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        );
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap()
    }

    #[tokio::test]
    async fn a_title_is_found_by_its_id_and_never_by_its_name_alone() {
        let app = axum::Router::new()
            .route(
                "/library/sections",
                get(|| async {
                    axum::Json(json!({"MediaContainer":{"Directory":[
                        {"key":"1","title":"Films","type":"movie"},
                        {"key":"2","title":"Series","type":"show"}
                    ]}}))
                }),
            )
            .route(
                "/library/sections/{key}/all",
                get(
                    |Path(key): Path<String>, RawQuery(query): RawQuery| async move {
                        let query = query.unwrap_or_default();
                        assert!(query.contains("includeGuids=1"), "{query}");
                        assert!(
                            query.contains("title=A+Film&")
                                || query.contains("title=Death+and+Things&"),
                            "{query}"
                        );
                        let (kind, name) = match key.as_str() {
                            "1" => ("type=1&", "found-films"),
                            _ => ("type=2&", "found-series"),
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
            std::env::temp_dir().join(format!("paapeos-plex-find-{}", std::process::id()));
        std::fs::write(&token_file, "fixture-plex-token").unwrap();
        let plex = Plex::new(
            Client::new(),
            &format!("http://{address}"),
            None,
            token_file.clone(),
        );
        // The first of the listing has the same name and another id.
        let film = plex.catalog_find("A Film", Some(603), None).await.unwrap();
        assert_eq!(film.as_deref(), Some("123"));
        let other = plex.catalog_find("A Film", Some(999), None).await.unwrap();
        assert_eq!(other, None);
        let series = plex
            .catalog_find("A Film", None, Some(377_543))
            .await
            .unwrap();
        assert_eq!(series.as_deref(), Some("800"));
        assert_eq!(plex.catalog_find("A Film", None, None).await.unwrap(), None);
        // A comma would ask for either side of it: the longest part is asked,
        // and the id says which of what answers it is.
        let comma = plex
            .catalog_find("Love, Death and Things", None, Some(377_543))
            .await
            .unwrap();
        assert_eq!(comma.as_deref(), Some("800"));
        // Nothing left to ask for.
        let nothing = plex.catalog_find(" , ", Some(603), None).await.unwrap();
        assert_eq!(nothing, None);
        server.abort();
        std::fs::remove_file(token_file).unwrap();
    }
}
