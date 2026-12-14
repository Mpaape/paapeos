//! Repositories of a Forgejo or Gitea server.

use crate::http::{base, json, secret, text};
use async_trait::async_trait;
use paapeos_core::model::Repository;
use paapeos_core::ports::{CodeProvider, ProviderResult};
use reqwest::Client;
use serde_json::Value;
use std::path::PathBuf;

pub struct Forgejo {
    client: Client,
    url: String,
    name: String,
    token_file: Option<PathBuf>,
}

impl Forgejo {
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

    async fn repositories(&self) -> ProviderResult<Vec<Repository>> {
        let mut request = self
            .client
            .get(format!("{}/api/v1/repos/search", self.url))
            .query(&[("limit", "50"), ("sort", "updated"), ("order", "desc")]);
        if let Some(path) = &self.token_file {
            let token = secret(path, "code host token").await?;
            request = request.header("Authorization", format!("token {token}"));
        }
        Ok(parse_repositories(&json(request, "code host").await?))
    }
}

pub fn parse_repositories(body: &Value) -> Vec<Repository> {
    body.get("data")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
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
        .collect()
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
        let repositories = parse_repositories(&body);
        assert_eq!(repositories.len(), 2);
        assert_eq!(repositories[0].full_name, "ana/site");
        assert!(repositories[0].private);
        assert_eq!(repositories[0].open_issues, 3);
        assert_eq!(repositories[1].description, "");
        assert!(!repositories[1].private);
        assert!(parse_repositories(&json!({})).is_empty());
    }
}
