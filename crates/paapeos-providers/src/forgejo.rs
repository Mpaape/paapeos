//! Repositories of a Forgejo or Gitea server.

use crate::http::{base, expect, json_with_headers, secret, text};
use async_trait::async_trait;
use paapeos_core::model::Repository;
use paapeos_core::ports::{CodeProvider, ProviderResult};
use reqwest::Client;
use serde_json::Value;
use std::path::PathBuf;

/// A [`CodeProvider`] that lists the repositories of a Forgejo or Gitea
/// server (`/api/v1/repos/search`), page by page.
pub struct Forgejo {
    client: Client,
    url: String,
    name: String,
    token_file: Option<PathBuf>,
}

impl Forgejo {
    /// A server at `url`, shown as `name` ("Forgejo" when `None`).
    /// `token_file`, when set, is sent as an access token.
    pub fn new(
        client: Client,
        url: &str,
        name: Option<&str>,
        token_file: Option<PathBuf>,
    ) -> Forgejo {
        Forgejo {
            client,
            url: base(url),
            name: name.unwrap_or("Forgejo").to_string(),
            token_file,
        }
    }
}

#[async_trait]
impl CodeProvider for Forgejo {
    fn name(&self) -> String {
        self.name.clone()
    }

    /// Pages through `GET /api/v1/repos/search`, `PAGE_SIZE` at a time,
    /// until the `X-Total-Count` the server reports is reached, a page comes
    /// back short, or `MAX_PAGES` pages were read.
    async fn repositories(&self) -> ProviderResult<Vec<Repository>> {
        let token = match &self.token_file {
            Some(path) => Some(secret(path, "code host token").await?),
            None => None,
        };
        let mut repositories: Vec<Repository> = Vec::new();
        for page in 1..=MAX_PAGES {
            let mut request = self
                .client
                .get(format!("{}/api/v1/repos/search", self.url))
                .query(&[
                    ("limit", PAGE_SIZE.to_string()),
                    ("page", page.to_string()),
                    ("sort", "updated".to_string()),
                    ("order", "desc".to_string()),
                ]);
            if let Some(token) = &token {
                request = request.header("Authorization", format!("token {token}"));
            }
            let (headers, body) = json_with_headers(request, "code host").await?;
            let listed = expect(body.get("data"), "code host", "repository")?.len();
            repositories.extend(parse_repositories(&body)?);
            let total = headers
                .get("x-total-count")
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.parse::<usize>().ok());
            let done = listed < PAGE_SIZE || total.is_some_and(|total| repositories.len() >= total);
            if done {
                break;
            }
        }
        repositories.dedup_by(|a, b| a.full_name == b.full_name);
        Ok(repositories)
    }
}

/// Repositories asked per page.
const PAGE_SIZE: usize = 50;
/// Most pages read: 1000 repositories.
const MAX_PAGES: usize = 20;

/// Reads one page of `GET /api/v1/repos/search`. Repositories without a
/// name or a page are skipped.
///
/// # Errors
///
/// [`ProviderError::Invalid`](paapeos_core::ports::ProviderError::Invalid)
/// when the body has no `data` list.
pub fn parse_repositories(body: &Value) -> ProviderResult<Vec<Repository>> {
    Ok(expect(body.get("data"), "code host", "repository")?
        .iter()
        .filter_map(|item| {
            Some(Repository {
                full_name: text(item, "/full_name")?,
                url: text(item, "/html_url")?,
                description: text(item, "/description").unwrap_or_default(),
                private: item
                    .get("private")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                updated_at: text(item, "/updated_at"),
                open_issues: item
                    .get("open_issues_count")
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn repositories_are_read_and_incomplete_ones_are_skipped() {
        let body = json!({ "ok": true, "data": [
            { "full_name": "ana/site", "html_url": "https://git.example.test/ana/site",
              "description": "The site", "private": true, "updated_at": "2026-01-02T03:04:05Z",
              "open_issues_count": 3 },
            { "full_name": "ana/empty", "html_url": "https://git.example.test/ana/empty" },
            { "description": "no name" }
        ]});
        let repositories = parse_repositories(&body).unwrap();
        assert_eq!(repositories.len(), 2);
        assert_eq!(repositories[0].full_name, "ana/site");
        assert!(repositories[0].private);
        assert_eq!(repositories[0].open_issues, 3);
        assert_eq!(repositories[1].description, "");
        assert!(!repositories[1].private);
        assert!(parse_repositories(&json!({})).is_err());
    }
}
