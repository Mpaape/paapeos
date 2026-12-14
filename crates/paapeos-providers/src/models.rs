//! Model sources for the machine-learning module.

use crate::http::{base, json, secret, text};
use async_trait::async_trait;
use paapeos_core::model::Model;
use paapeos_core::ports::{ModelProvider, ProviderError, ProviderResult};
use reqwest::Client;
use serde_json::Value;
use std::path::PathBuf;

/// Any server that implements `GET /v1/models` (Ollama, llama.cpp, vLLM, mistral.rs...).
pub struct OpenAiCompatible {
    client: Client,
    url: String,
    name: String,
    api_key_file: Option<PathBuf>,
}

impl OpenAiCompatible {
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
        let mut request = self.client.get(format!("{}/v1/models", self.url));
        if let Some(path) = &self.api_key_file {
            let key = tokio::fs::read_to_string(path).await.map_err(|error| {
                ProviderError::Invalid(format!("cannot read API key {}: {error}", path.display()))
            })?;
            request = request.bearer_auth(key.trim());
        }
        Ok(parse_openai_models(&json(request, "model server").await?))
    }
}

pub fn parse_openai_models(body: &Value) -> Vec<Model> {
    let mut models: Vec<Model> = body
        .get("data")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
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
    models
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

    async fn models(&self) -> ProviderResult<Vec<Model>> {
        let mut request = self
            .client
            .get(format!("{}/api/models", self.url))
            .query(&[("limit", "1000")]);
        if let Some(author) = &self.author {
            request = request.query(&[("author", author.as_str())]);
        }
        if let Some(path) = &self.token_file {
            request = request.bearer_auth(secret(path, "hub token").await?);
        }
        Ok(parse_hub_models(
            &json(request, "model hub").await?,
            &self.url,
        ))
    }
}

pub fn parse_hub_models(body: &Value, hub_url: &str) -> Vec<Model> {
    let mut models: Vec<Model> = body
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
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
    models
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

    async fn models(&self) -> ProviderResult<Vec<Model>> {
        let mut request = self
            .client
            .get(format!("{}/api/hangar/v1/repos", self.url))
            .query(&[("limit", "200")]);
        if let Some(path) = &self.token_file {
            request = request.bearer_auth(secret(path, "hub token").await?);
        }
        Ok(parse_hangar_repos(
            &json(request, "Hangar").await?,
            &self.url,
        ))
    }
}

pub fn parse_hangar_repos(body: &Value, hub_url: &str) -> Vec<Model> {
    let mut models: Vec<Model> = body
        .get("items")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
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
    models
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
        let models = parse_hangar_repos(&body, "http://h");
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
        let models = parse_openai_models(&body);
        assert_eq!(models[0].id, "alpha");
        assert_eq!(models[1].owner.as_deref(), Some("library"));
    }

    #[test]
    fn an_unexpected_body_lists_nothing() {
        assert!(parse_openai_models(&json!({"error": "x"})).is_empty());
    }

    #[test]
    fn reads_hub_models_and_links_them_to_their_own_hub() {
        let body = json!([{"id": "someone/tiny-model", "private": false}]);
        let models = parse_hub_models(&body, "http://hub.example.test");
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
