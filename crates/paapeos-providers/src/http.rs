//! The HTTP client every adapter shares, and the `[http]` section of the
//! configuration file that tunes it.

use paapeos_core::ports::{ProviderError, ProviderResult};
use reqwest::{Client, RequestBuilder};
use serde::Deserialize;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// How the adapters talk to the services: the `[http]` section.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct HttpSettings {
    /// Time limit for each request to a provider.
    pub timeout_seconds: u64,
    /// Extra certificate authorities (PEM) to trust, e.g. an internal CA.
    pub extra_ca_files: Vec<PathBuf>,
}

impl Default for HttpSettings {
    fn default() -> Self {
        HttpSettings {
            timeout_seconds: 5,
            extra_ca_files: Vec::new(),
        }
    }
}

/// Builds the HTTP client shared by the providers.
pub fn client(config: &HttpSettings, extra_ca: Option<&PathBuf>) -> ProviderResult<Client> {
    let mut builder = Client::builder()
        .timeout(Duration::from_secs(config.timeout_seconds.max(1)))
        .user_agent(concat!("paapeos/", env!("CARGO_PKG_VERSION")));
    for path in config.extra_ca_files.iter().chain(extra_ca) {
        let pem = std::fs::read(path).map_err(|error| {
            ProviderError::Invalid(format!("cannot read CA file {}: {error}", path.display()))
        })?;
        let certificates = reqwest::Certificate::from_pem_bundle(&pem).map_err(|error| {
            ProviderError::Invalid(format!("invalid CA file {}: {error}", path.display()))
        })?;
        for certificate in certificates {
            builder = builder.add_root_certificate(certificate);
        }
    }
    builder
        .build()
        .map_err(|error| ProviderError::Invalid(format!("cannot build HTTP client: {error}")))
}

/// Sends a request and reads a JSON body, naming the provider in any error.
pub(crate) async fn json(request: RequestBuilder, provider: &str) -> ProviderResult<Value> {
    let response = request.send().await.map_err(|error| {
        let message = format!("{provider}: {}", describe(&error));
        if error.is_timeout() {
            ProviderError::Timeout(message)
        } else {
            ProviderError::Unreachable(message)
        }
    })?;
    let status = response.status();
    if !status.is_success() {
        return Err(status_error(provider, status.as_u16()));
    }
    response
        .json::<Value>()
        .await
        .map_err(|error| ProviderError::Invalid(format!("{provider}: {}", describe(&error))))
}

/// The error for an HTTP status that is not a success.
pub(crate) fn status_error(provider: &str, status: u16) -> ProviderError {
    let message = format!("{provider}: HTTP {status}");
    match status {
        401 | 403 => ProviderError::Unauthorized(message),
        404 | 410 => ProviderError::NotFound(message),
        405 | 501 => ProviderError::Unsupported(message),
        408 | 504 => ProviderError::Timeout(message),
        _ => ProviderError::Unreachable(message),
    }
}

/// A short reason, without the URL (which may carry credentials in its query).
fn describe(error: &reqwest::Error) -> String {
    if error.is_timeout() {
        "timed out".to_string()
    } else if error.is_connect() {
        "connection failed".to_string()
    } else if error.is_decode() {
        "response is not valid JSON".to_string()
    } else {
        "request failed".to_string()
    }
}

/// Reads a token from a file, on every request, so a rotated token is picked up.
pub(crate) async fn secret(path: &Path, what: &str) -> ProviderResult<String> {
    let raw = tokio::fs::read_to_string(path).await.map_err(|error| {
        ProviderError::Invalid(format!("cannot read {what} {}: {error}", path.display()))
    })?;
    Ok(raw.trim().to_string())
}

pub(crate) fn base(url: &str) -> String {
    url.trim_end_matches('/').to_string()
}

pub(crate) fn text(value: &Value, pointer: &str) -> Option<String> {
    value
        .pointer(pointer)
        .and_then(Value::as_str)
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statuses_map_to_typed_errors() {
        assert!(matches!(
            status_error("x", 401),
            ProviderError::Unauthorized(_)
        ));
        assert!(matches!(
            status_error("x", 403),
            ProviderError::Unauthorized(_)
        ));
        assert!(matches!(status_error("x", 404), ProviderError::NotFound(_)));
        assert!(matches!(status_error("x", 504), ProviderError::Timeout(_)));
        assert!(matches!(
            status_error("x", 501),
            ProviderError::Unsupported(_)
        ));
        let error = status_error("gatus", 500);
        assert!(matches!(error, ProviderError::Unreachable(_)));
        assert_eq!(error.to_string(), "gatus: HTTP 500");
    }
}
