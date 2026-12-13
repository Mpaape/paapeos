//! Model sources for the machine-learning module.

use crate::http::{base, json, text};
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
                url: None,
            })
        })
        .collect();
    models.sort_by(|a, b| a.id.cmp(&b.id));
    models
}

/// Public models of a Hugging Face user or organization.
pub struct HuggingFace {
    client: Client,
    user: String,
}

impl HuggingFace {
    pub fn new(client: Client, user: &str) -> HuggingFace {
        HuggingFace {
            client,
            user: user.to_string(),
        }
    }
}

#[async_trait]
impl ModelProvider for HuggingFace {
    fn name(&self) -> String {
        format!("Hugging Face · {}", self.user)
    }

    async fn models(&self) -> ProviderResult<Vec<Model>> {
        let request = self
            .client
            .get("https://huggingface.co/api/models")
            .query(&[("author", self.user.as_str()), ("limit", "100")]);
        Ok(parse_huggingface_models(
            &json(request, "hugging face").await?,
        ))
    }
}

pub fn parse_huggingface_models(body: &Value) -> Vec<Model> {
    let mut models: Vec<Model> = body
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter_map(|item| {
            let id = text(item, "/id").or_else(|| text(item, "/modelId"))?;
            Some(Model {
                owner: id.split_once('/').map(|(owner, _)| owner.to_string()),
                url: Some(format!("https://huggingface.co/{id}")),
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
    fn reads_hugging_face_models() {
        let body = json!([{"id": "someone/tiny-model", "private": false}]);
        let models = parse_huggingface_models(&body);
        assert_eq!(models[0].owner.as_deref(), Some("someone"));
        assert_eq!(
            models[0].url.as_deref(),
            Some("https://huggingface.co/someone/tiny-model")
        );
    }
}
