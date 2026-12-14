//! Model sources for the machine-learning module.

use crate::http::{
    base, bearer, expect, json, json_with_headers, next_link, redirect_allowed, text,
};
use async_trait::async_trait;
use paapeos_core::model::Model;
use paapeos_core::ports::{ModelProvider, ProviderError, ProviderResult};
use reqwest::{Client, Url};
use serde_json::Value;
use std::collections::HashSet;
use std::path::PathBuf;

/// Most pages read from one source: a hub lists at most this many pages of
/// models, so a wrong filter cannot make paapeOS read a whole public hub.
const MAX_PAGES: usize = 10;

/// Any server that implements `GET /v1/models` (Ollama, llama.cpp, vLLM, mistral.rs...).
pub struct OpenAiCompatible {
    client: Client,
    url: String,
    name: String,
    api_key_file: Option<PathBuf>,
}

impl OpenAiCompatible {
    /// A server at `url`, shown as `name` (the address when `None`).
    /// `api_key_file`, when set, is sent as a bearer token.
    pub fn new(
        client: Client,
        url: &str,
        name: Option<&str>,
        api_key_file: Option<PathBuf>,
    ) -> OpenAiCompatible {
        let url = base(url);
        OpenAiCompatible {
            name: name.map(str::to_string).unwrap_or_else(|| url.clone()),
            client,
            url,
            api_key_file,
        }
    }
}

#[async_trait]
impl ModelProvider for OpenAiCompatible {
    fn name(&self) -> String {
        self.name.clone()
    }

    async fn models(&self) -> ProviderResult<Vec<Model>> {
        let request = self.client.get(format!("{}/v1/models", self.url));
        let request = bearer(request, self.api_key_file.as_deref(), "API key").await?;
        parse_openai_models(&json(request, "model server").await?)
    }
}

/// Reads `GET /v1/models`.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when the body has no `data` list.
pub fn parse_openai_models(body: &Value) -> ProviderResult<Vec<Model>> {
    let mut models: Vec<Model> = expect(body.get("data"), "model server", "model")?
        .iter()
        .filter_map(|item| {
            Some(Model {
                id: text(item, "/id")?,
                owner: text(item, "/owned_by"),
                ..Model::default()
            })
        })
        .collect();
    models.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(models)
}

const HUGGING_FACE: &str = "https://huggingface.co";

/// Any hub that speaks the Hugging Face Hub API: huggingface.co itself or a
/// self-hosted one (Hangar, `KohakuHub`, Olah...).
pub struct Hub {
    client: Client,
    url: String,
    name: String,
    author: Option<String>,
    token_file: Option<PathBuf>,
}

impl Hub {
    /// A hub at `url` (huggingface.co when `None`), shown as `name`.
    /// `author` limits the list to one user or organization, and
    /// `token_file`, when set, is sent as a bearer token.
    pub fn new(
        client: Client,
        url: Option<&str>,
        name: Option<&str>,
        author: Option<&str>,
        token_file: Option<PathBuf>,
    ) -> Hub {
        let url = base(url.unwrap_or(HUGGING_FACE));
        let name = match (name, author) {
            (Some(name), _) => name.to_string(),
            (None, Some(author)) if url == HUGGING_FACE => format!("Hugging Face · {author}"),
            (None, Some(author)) => format!("{url} · {author}"),
            (None, None) => url.clone(),
        };
        Hub {
            client,
            url,
            name,
            author: author.map(str::to_string),
            token_file,
        }
    }
}

#[async_trait]
impl ModelProvider for Hub {
    fn name(&self) -> String {
        self.name.clone()
    }

    /// Pages through `GET /api/models` by its `Link` header, at most
    /// `MAX_PAGES` pages, and only on the hub's own address: the token
    /// never goes to a host a `Link` header names.
    async fn models(&self) -> ProviderResult<Vec<Model>> {
        let first = Url::parse(&format!("{}/api/models", self.url))
            .map_err(|_| ProviderError::Invalid("model hub: invalid url".to_string()))?;
        let mut page = first.clone();
        {
            let mut query = page.query_pairs_mut();
            query.append_pair("limit", "1000");
            if let Some(author) = &self.author {
                query.append_pair("author", author);
            }
        }
        let mut models = Vec::new();
        for _ in 0..MAX_PAGES {
            let request = self.client.get(page.clone());
            let request = bearer(request, self.token_file.as_deref(), "hub token").await?;
            let (headers, body) = json_with_headers(request, "model hub").await?;
            models.extend(parse_hub_models(&body, &self.url)?);
            match next_link(&headers).and_then(|next| Url::parse(&next).ok()) {
                Some(next) if redirect_allowed(&first, &next) && next != page => page = next,
                _ => break,
            }
        }
        models.sort_by(|a, b| a.id.cmp(&b.id));
        models.dedup_by(|a, b| a.id == b.id);
        Ok(models)
    }
}

/// Reads one page of `GET /api/models` of a Hugging Face-compatible hub.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when the body is not a list.
pub fn parse_hub_models(body: &Value, hub_url: &str) -> ProviderResult<Vec<Model>> {
    let mut models: Vec<Model> = expect(Some(body), "model hub", "model")?
        .iter()
        .filter_map(|item| {
            let id = text(item, "/id").or_else(|| text(item, "/modelId"))?;
            Some(Model {
                owner: id.split_once('/').map(|(owner, _)| owner.to_string()),
                url: Some(format!("{hub_url}/{id}")),
                id,
                ..Model::default()
            })
        })
        .collect();
    models.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(models)
}

/// A Hangar hub, read through its own API. Unlike the Hugging Face API it
/// mirrors, this one says how much of each repository is really stored.
pub struct Hangar {
    client: Client,
    url: String,
    name: String,
    token_file: Option<PathBuf>,
}

impl Hangar {
    /// A Hangar at `url`, shown as `name` (the address when `None`).
    /// `token_file`, when set, is sent as a bearer token.
    pub fn new(
        client: Client,
        url: &str,
        name: Option<&str>,
        token_file: Option<PathBuf>,
    ) -> Hangar {
        let url = base(url);
        Hangar {
            name: name.map(str::to_string).unwrap_or_else(|| url.clone()),
            client,
            url,
            token_file,
        }
    }
}

#[async_trait]
impl ModelProvider for Hangar {
    fn name(&self) -> String {
        self.name.clone()
    }

    /// Pages through `GET /api/hangar/v1/repos`: by `next_cursor` when the
    /// answer has one, else by `offset` while pages come back full. Stops at
    /// `MAX_PAGES`, or when a page brings nothing new (a server that ignores
    /// the offset).
    async fn models(&self) -> ProviderResult<Vec<Model>> {
        const PAGE: usize = 200;
        let mut models: Vec<Model> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        let mut next: Option<(&str, String)> = None;
        for _ in 0..MAX_PAGES {
            let mut request = self
                .client
                .get(format!("{}/api/hangar/v1/repos", self.url))
                .query(&[("limit", PAGE.to_string())]);
            if let Some((key, value)) = &next {
                request = request.query(&[(key, value)]);
            }
            let request = bearer(request, self.token_file.as_deref(), "hub token").await?;
            let body = json(request, "Hangar").await?;
            let page = parse_hangar_repos(&body, &self.url)?;
            let listed = expect(body.get("items"), "Hangar", "repository")?.len();
            let before = seen.len();
            for model in page {
                if seen.insert(model.id.clone()) {
                    models.push(model);
                }
            }
            if seen.len() == before {
                break;
            }
            next = match text(&body, "/next_cursor").filter(|cursor| !cursor.is_empty()) {
                Some(cursor) => Some(("cursor", cursor)),
                None if listed >= PAGE => Some(("offset", seen.len().to_string())),
                None => break,
            };
        }
        models.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(models)
    }
}

/// Reads one page of Hangar's `GET /api/hangar/v1/repos`.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when the body has no `items` list.
pub fn parse_hangar_repos(body: &Value, hub_url: &str) -> ProviderResult<Vec<Model>> {
    let mut models: Vec<Model> = expect(body.get("items"), "Hangar", "repository")?
        .iter()
        .filter_map(|item| {
            let id = text(item, "/id")?;
            let mirrored = item.get("mirror").and_then(Value::as_bool).unwrap_or(false);
            Some(Model {
                owner: text(item, "/namespace"),
                url: Some(format!("{hub_url}/{id}")),
                stored_bytes: item.get("present_bytes").and_then(Value::as_u64),
                total_bytes: item.get("size_bytes").and_then(Value::as_u64),
                copy_state: if mirrored {
                    text(item, "/mirror_status/status")
                } else {
                    Some("own".to_string())
                },
                id,
            })
        })
        .collect();
    models.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(models)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_hangar_repo_says_how_much_is_really_stored() {
        let body = json!({"items": [
            {"id": "b/mirrored", "namespace": "b", "mirror": true, "mirror_status": {"status": "partial"},
             "present_bytes": 0, "size_bytes": 5000},
            {"id": "a/mine", "namespace": "a", "mirror": false, "present_bytes": 7, "size_bytes": 7}
        ]});
        let models = parse_hangar_repos(&body, "http://h").unwrap();
        assert_eq!(models[0].id, "a/mine");
        assert_eq!(models[0].copy_state.as_deref(), Some("own"));
        assert_eq!(models[1].stored_bytes, Some(0));
        assert_eq!(models[1].total_bytes, Some(5000));
        assert_eq!(models[1].copy_state.as_deref(), Some("partial"));
        assert_eq!(models[1].url.as_deref(), Some("http://h/b/mirrored"));
    }

    #[test]
    fn reads_an_openai_model_list() {
        let body = json!({"object": "list", "data": [{"id": "zeta", "owned_by": "library"}, {"id": "alpha"}]});
        let models = parse_openai_models(&body).unwrap();
        assert_eq!(models[0].id, "alpha");
        assert_eq!(models[1].owner.as_deref(), Some("library"));
    }

    #[test]
    fn an_unexpected_body_is_an_error_not_an_empty_list() {
        for error in [
            parse_openai_models(&json!({"error": "x"})).unwrap_err(),
            parse_hub_models(&json!({"error": "x"}), "http://h").unwrap_err(),
            parse_hangar_repos(&json!({"detail": "x"}), "http://h").unwrap_err(),
        ] {
            assert!(matches!(error, ProviderError::Invalid(_)), "{error}");
        }
        assert!(parse_openai_models(&json!({"data": []}))
            .unwrap()
            .is_empty());
    }

    #[test]
    fn reads_hub_models_and_links_them_to_their_own_hub() {
        let body = json!([{"id": "someone/tiny-model", "private": false}]);
        let models = parse_hub_models(&body, "http://hub.example.test").unwrap();
        assert_eq!(models[0].owner.as_deref(), Some("someone"));
        assert_eq!(
            models[0].url.as_deref(),
            Some("http://hub.example.test/someone/tiny-model")
        );
    }

    #[test]
    fn a_hub_is_named_after_what_is_known_about_it() {
        let client = Client::new();
        let named = Hub::new(client.clone(), Some("http://h"), Some("Hangar"), None, None);
        assert_eq!(named.name(), "Hangar");
        let author = Hub::new(client.clone(), None, None, Some("someone"), None);
        assert_eq!(author.name(), "Hugging Face · someone");
        let bare = Hub::new(client, Some("http://h/"), None, None, None);
        assert_eq!(bare.name(), "http://h");
    }
}
