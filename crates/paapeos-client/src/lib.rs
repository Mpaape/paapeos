//! A typed client for a paapeOS server: the JSON API under `/api/v1/` and
//! the Model Context Protocol endpoint at `/mcp`.
//!
//! Answers are read into the same types the server writes them from
//! (`paapeos-core` and `paapeos-app`), so a field that changes on one side
//! breaks the build on the other. Each method also has a raw form,
//! [`Client::get_json`], for callers that want the JSON exactly as sent (the
//! command line's `--json`).
//!
//! The client talks HTTP with [rustls](https://docs.rs/rustls) and the
//! Mozilla root certificates; an extra certificate authority (an internal CA)
//! can be added with [`ClientConfig::extra_ca_pem`]. It never follows a
//! redirect, so the bearer token is only ever sent to the configured server.
//!
//! # Examples
//!
//! ```no_run
//! # async fn run() -> Result<(), paapeos_client::ClientError> {
//! use paapeos_client::{Client, ClientConfig};
//! use paapeos_core::model::Module;
//!
//! let config = ClientConfig::new("https://paapeos.homelab.example")?
//!     .with_token("paapeos_0123456789abcdef");
//! let client = Client::new(config)?;
//! let overview = client.overview().await?;
//! println!("{:?}", overview.health);
//! let screen = client.screen(Module::Infra).await?;
//! println!("{} blocks", screen.blocks.len());
//! # Ok(())
//! # }
//! ```

mod error;
mod types;

pub use error::ClientError;
pub use reqwest::Url;
pub use types::{RestartOutcome, RouteInfo, ToolInfo, ToolResult, Version, WhoAmI};

use paapeos_app::{
    Code, Infra, MachineLearning, Media, Monitoring, Network, Overview, Storage, Vault,
};
use paapeos_core::config::HostEntry;
use paapeos_core::model::{
    Agent, App, AuditEvent, HealthSample, Module, WorkloadKind, WorkloadRef,
};
use paapeos_core::presentation::i18n::Lang;
use paapeos_core::presentation::ui::Screen;
use paapeos_core::service::{AdapterInfo, ServiceStatus};
use paapeos_core::Section;
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, ACCEPT_LANGUAGE, AUTHORIZATION};
use reqwest::{redirect, Method, StatusCode};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// The MCP protocol revision this client asks for.
pub const MCP_PROTOCOL_VERSION: &str = "2025-06-18";

/// How to reach a server.
#[derive(Clone)]
pub struct ClientConfig {
    base: Url,
    token: Option<String>,
    timeout: Duration,
    extra_ca_pem: Vec<Vec<u8>>,
    lang: Option<Lang>,
    system_proxy: bool,
}

impl std::fmt::Debug for ClientConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClientConfig")
            .field("base", &self.base.as_str())
            .field("token", &self.token.as_ref().map(|_| "<redacted>"))
            .field("timeout", &self.timeout)
            .field("extra_ca_pem", &self.extra_ca_pem.len())
            .field("lang", &self.lang)
            .field("system_proxy", &self.system_proxy)
            .finish()
    }
}

impl ClientConfig {
    /// A configuration for the server at `url` (`http` or `https`), with no
    /// token, a 10 second time limit and the system proxy settings.
    ///
    /// # Errors
    ///
    /// [`ClientError::Config`] when `url` is not an `http` or `https` URL.
    pub fn new(url: &str) -> Result<ClientConfig, ClientError> {
        let mut base = Url::parse(url.trim())
            .map_err(|error| ClientError::Config(format!("server address {url:?}: {error}")))?;
        if !matches!(base.scheme(), "http" | "https") || base.host_str().is_none() {
            return Err(ClientError::Config(format!(
                "server address {url:?} must be an http:// or https:// URL"
            )));
        }
        if !base.username().is_empty() || base.password().is_some() {
            return Err(ClientError::Config(
                "put the token in the configuration, not in the server address".into(),
            ));
        }
        base.set_query(None);
        base.set_fragment(None);
        if !base.path().ends_with('/') {
            let path = format!("{}/", base.path());
            base.set_path(&path);
        }
        Ok(ClientConfig {
            base,
            token: None,
            timeout: Duration::from_secs(10),
            extra_ca_pem: Vec::new(),
            lang: None,
            system_proxy: true,
        })
    }

    /// Sends this API token as `Authorization: Bearer`.
    #[must_use]
    pub fn with_token(mut self, token: impl Into<String>) -> ClientConfig {
        let token = token.into();
        self.token = (!token.trim().is_empty()).then(|| token.trim().to_string());
        self
    }

    /// The time limit for each request (at least one second).
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> ClientConfig {
        self.timeout = timeout.max(Duration::from_secs(1));
        self
    }

    /// Also trusts the certificate authorities in this PEM bundle.
    #[must_use]
    pub fn extra_ca_pem(mut self, pem: Vec<u8>) -> ClientConfig {
        self.extra_ca_pem.push(pem);
        self
    }

    /// Asks for screens in this language (`Accept-Language`).
    #[must_use]
    pub fn with_lang(mut self, lang: Lang) -> ClientConfig {
        self.lang = Some(lang);
        self
    }

    /// Whether to use the proxy named by `HTTPS_PROXY` and the like (the
    /// default). Turn it off to always connect directly.
    #[must_use]
    pub fn system_proxy(mut self, enabled: bool) -> ClientConfig {
        self.system_proxy = enabled;
        self
    }

    /// The server's base address, always ending in `/`.
    #[must_use]
    pub fn base(&self) -> &Url {
        &self.base
    }

    /// Whether a token is set.
    #[must_use]
    pub fn has_token(&self) -> bool {
        self.token.is_some()
    }
}

/// A client for one server. Cheap to clone; clones share connections.
#[derive(Debug, Clone)]
pub struct Client {
    http: reqwest::Client,
    base: Url,
    next_id: std::sync::Arc<AtomicU64>,
}

impl Client {
    /// Builds a client.
    ///
    /// # Errors
    ///
    /// [`ClientError::Config`] when a CA bundle is not valid PEM, the token
    /// cannot be sent in a header, or the TLS stack cannot start.
    pub fn new(config: ClientConfig) -> Result<Client, ClientError> {
        let mut headers = HeaderMap::new();
        headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
        if let Some(token) = &config.token {
            let mut value = HeaderValue::from_str(&format!("Bearer {token}")).map_err(|_| {
                ClientError::Config("the token holds characters a header cannot carry".into())
            })?;
            value.set_sensitive(true);
            headers.insert(AUTHORIZATION, value);
        }
        if let Some(lang) = config.lang {
            headers.insert(ACCEPT_LANGUAGE, HeaderValue::from_static(lang.code()));
        }
        let mut builder = reqwest::Client::builder()
            .timeout(config.timeout)
            .connect_timeout(config.timeout)
            .redirect(redirect::Policy::none())
            .default_headers(headers)
            .user_agent(concat!("paapeos-client/", env!("CARGO_PKG_VERSION")));
        if !config.system_proxy {
            builder = builder.no_proxy();
        }
        for pem in &config.extra_ca_pem {
            let certificates = reqwest::Certificate::from_pem_bundle(pem)
                .map_err(|error| ClientError::Config(format!("invalid CA bundle: {error}")))?;
            if certificates.is_empty() {
                return Err(ClientError::Config(
                    "the CA bundle holds no certificate".into(),
                ));
            }
            for certificate in certificates {
                builder = builder.add_root_certificate(certificate);
            }
        }
        let http = builder
            .build()
            .map_err(|error| ClientError::Config(format!("cannot start HTTP: {error}")))?;
        Ok(Client {
            http,
            base: config.base,
            next_id: std::sync::Arc::new(AtomicU64::new(1)),
        })
    }

    /// The server's base address.
    #[must_use]
    pub fn base(&self) -> &Url {
        &self.base
    }

    fn url(&self, path: &str) -> Result<Url, ClientError> {
        self.base
            .join(path.trim_start_matches('/'))
            .map_err(|error| ClientError::Config(format!("path {path:?}: {error}")))
    }

    /// Sends one request and returns the status and body of any answer.
    async fn send(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<(StatusCode, String), ClientError> {
        let mut request = self.http.request(method, self.url(path)?);
        if let Some(body) = body {
            request = request.json(body);
        }
        let response = request
            .send()
            .await
            .map_err(|error| describe(&error, path))?;
        let status = response.status();
        let text = response
            .text()
            .await
            .map_err(|error| describe(&error, path))?;
        Ok((status, text))
    }

    /// Sends one request and fails on any status that is not a success.
    async fn text(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<String, ClientError> {
        let (status, text) = self.send(method, path, body).await?;
        if status.is_success() {
            Ok(text)
        } else if status.is_redirection() {
            Err(ClientError::Status {
                status: status.as_u16(),
                message: format!("{path} redirects, which this client does not follow"),
            })
        } else {
            Err(ClientError::from_status(status.as_u16(), path, &text))
        }
    }

    /// `GET` a path and read its JSON into `T`.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; [`ClientError::Decode`] when the answer is not a `T`.
    pub async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, ClientError> {
        let text = self.text(Method::GET, path, None).await?;
        decode(path, &text)
    }

    /// `GET` a path and return its JSON as sent.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; [`ClientError::Decode`] when the answer is not JSON.
    pub async fn get_json(&self, path: &str) -> Result<Value, ClientError> {
        self.get(path).await
    }

    /// `GET /healthz`: the liveness probe, which needs no token.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`] when the server does not answer `200`.
    pub async fn health(&self) -> Result<String, ClientError> {
        self.text(Method::GET, "healthz", None)
            .await
            .map(|text| text.trim().to_string())
    }

    /// `GET /api/v1/version`.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn version(&self) -> Result<Version, ClientError> {
        self.get("api/v1/version").await
    }

    /// `GET /api/v1/whoami`.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; [`ClientError::Unauthorized`] for a token the
    /// server does not accept.
    pub async fn whoami(&self) -> Result<WhoAmI, ClientError> {
        self.get("api/v1/whoami").await
    }

    /// `GET /api/v1/routes`: every route the server answers.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn routes(&self) -> Result<Vec<RouteInfo>, ClientError> {
        self.get("api/v1/routes").await
    }

    /// `GET /api/v1/overview`.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn overview(&self) -> Result<Overview, ClientError> {
        self.get("api/v1/overview").await
    }

    /// `GET /api/v1/apps`.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn apps(&self) -> Result<Section<Vec<App>>, ClientError> {
        self.get("api/v1/apps").await
    }

    /// `GET /api/v1/media`.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn media(&self) -> Result<Media, ClientError> {
        self.get("api/v1/media").await
    }

    /// `GET /api/v1/code`.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn code(&self) -> Result<Code, ClientError> {
        self.get("api/v1/code").await
    }

    /// `GET /api/v1/agents`.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn agents(&self) -> Result<Section<Vec<Agent>>, ClientError> {
        self.get("api/v1/agents").await
    }

    /// `GET /api/v1/infra`.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn infra(&self) -> Result<Infra, ClientError> {
        self.get("api/v1/infra").await
    }

    /// `GET /api/v1/storage`.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn storage(&self) -> Result<Storage, ClientError> {
        self.get("api/v1/storage").await
    }

    /// `GET /api/v1/network`: DNS, load balancers and ingress routes.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn network(&self) -> Result<Network, ClientError> {
        self.get("api/v1/network").await
    }

    /// `GET /api/v1/monitoring`.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn monitoring(&self) -> Result<Monitoring, ClientError> {
        self.get("api/v1/monitoring").await
    }

    /// `GET /api/v1/ml`.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn machine_learning(&self) -> Result<MachineLearning, ClientError> {
        self.get("api/v1/ml").await
    }

    /// `GET /api/v1/vault`. Never carries secrets.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn vault(&self) -> Result<Vault, ClientError> {
        self.get("api/v1/vault").await
    }

    /// `GET /api/v1/services`: the service registry with each service's health.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn services(&self) -> Result<Vec<ServiceStatus>, ClientError> {
        self.get("api/v1/services").await
    }

    /// `GET /api/v1/inventory`.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn inventory(&self) -> Result<Vec<HostEntry>, ClientError> {
        self.get("api/v1/inventory").await
    }

    /// `GET /api/v1/adapters`.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn adapters(&self) -> Result<Vec<AdapterInfo>, ClientError> {
        self.get("api/v1/adapters").await
    }

    /// `GET /api/v1/audit?limit=`: the audit log, newest first.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn audit(&self, limit: usize) -> Result<Section<Vec<AuditEvent>>, ClientError> {
        self.get(&format!("api/v1/audit?limit={limit}")).await
    }

    /// `GET /api/v1/history/{service}?limit=`: one service's health samples.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; [`ClientError::NotFound`] for a service the
    /// server does not know.
    pub async fn history(
        &self,
        service: &str,
        limit: usize,
    ) -> Result<Section<Vec<HealthSample>>, ClientError> {
        self.get(&history_path(service, limit)).await
    }

    /// `GET /api/v1/ui/{module}`: one module's screen, as blocks, in the
    /// language of [`ClientConfig::with_lang`].
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn screen(&self, module: Module) -> Result<Screen, ClientError> {
        self.get(&format!("api/v1/ui/{}", module.slug())).await
    }

    /// `GET /api/v1/context`: the Markdown document for agents.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn context(&self) -> Result<String, ClientError> {
        self.text(Method::GET, "api/v1/context", None).await
    }

    /// `POST /api/v1/actions/restart`: a rolling restart of a workload.
    ///
    /// A refused or failed restart is not an error: it comes back as an
    /// [`RestartOutcome`] whose event says why, as the server audited it.
    ///
    /// # Errors
    ///
    /// [`ClientError::Unauthorized`] without a token, and any error that
    /// left no audit event.
    pub async fn restart(
        &self,
        kind: WorkloadKind,
        workload: &WorkloadRef,
    ) -> Result<RestartOutcome, ClientError> {
        let path = "api/v1/actions/restart";
        let body = json!({
            "namespace": workload.namespace,
            "kind": kind.as_str(),
            "name": workload.name,
        });
        let (status, text) = self.send(Method::POST, path, Some(&body)).await?;
        match serde_json::from_str::<AuditEvent>(&text) {
            Ok(event) => Ok(RestartOutcome {
                status: status.as_u16(),
                event,
            }),
            Err(_) if !status.is_success() => {
                Err(ClientError::from_status(status.as_u16(), path, &text))
            }
            Err(error) => Err(ClientError::Decode {
                path: path.into(),
                message: error.to_string(),
            }),
        }
    }

    /// Sends one JSON-RPC request to `/mcp` and returns its `result`.
    ///
    /// # Errors
    ///
    /// [`ClientError::Mcp`] for a JSON-RPC error, or any other [`ClientError`].
    pub async fn mcp(&self, method: &str, params: Value) -> Result<Value, ClientError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let request = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        let (status, text) = self.send(Method::POST, "mcp", Some(&request)).await?;
        let answer: Value = match serde_json::from_str(&text) {
            Ok(answer) => answer,
            Err(_) if !status.is_success() => {
                return Err(ClientError::from_status(status.as_u16(), "/mcp", &text))
            }
            Err(error) => {
                return Err(ClientError::Decode {
                    path: "/mcp".into(),
                    message: error.to_string(),
                })
            }
        };
        if let Some(error) = answer.get("error") {
            return Err(ClientError::Mcp {
                code: error.get("code").and_then(Value::as_i64).unwrap_or(0),
                message: error
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
            });
        }
        if !status.is_success() {
            return Err(ClientError::from_status(status.as_u16(), "/mcp", &text));
        }
        answer
            .get("result")
            .cloned()
            .ok_or_else(|| ClientError::Decode {
                path: "/mcp".into(),
                message: "no result in the JSON-RPC answer".into(),
            })
    }

    /// The MCP tools the server offers (`tools/list`).
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn tools(&self) -> Result<Vec<ToolInfo>, ClientError> {
        let result = self.mcp("tools/list", json!({})).await?;
        let tools = result.get("tools").cloned().unwrap_or(Value::Null);
        serde_json::from_value(tools).map_err(|error| ClientError::Decode {
            path: "/mcp tools/list".into(),
            message: error.to_string(),
        })
    }

    /// Calls one MCP tool (`tools/call`) with its arguments.
    ///
    /// # Errors
    ///
    /// [`ClientError::Mcp`] for an unknown tool or bad arguments, or any
    /// other [`ClientError`]. A tool that reports a failure is not an error:
    /// see [`ToolResult::is_error`].
    pub async fn call_tool(&self, name: &str, arguments: Value) -> Result<ToolResult, ClientError> {
        let result = self
            .mcp(
                "tools/call",
                json!({ "name": name, "arguments": arguments }),
            )
            .await?;
        Ok(tool_result(&result))
    }
}

/// The path of a service's history, with the name escaped.
fn history_path(service: &str, limit: usize) -> String {
    let mut escaped = String::new();
    for byte in service.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                escaped.push(byte as char);
            }
            _ => escaped.push_str(&format!("%{byte:02X}")),
        }
    }
    format!("api/v1/history/{escaped}?limit={limit}")
}

fn tool_result(result: &Value) -> ToolResult {
    let text = result
        .get("content")
        .and_then(Value::as_array)
        .map(|parts| {
            parts
                .iter()
                .filter_map(|part| part.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default();
    ToolResult {
        text,
        structured: result.get("structuredContent").cloned(),
        is_error: result
            .get("isError")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    }
}

fn decode<T: DeserializeOwned>(path: &str, text: &str) -> Result<T, ClientError> {
    serde_json::from_str(text).map_err(|error| ClientError::Decode {
        path: format!("/{}", path.trim_start_matches('/')),
        message: error.to_string(),
    })
}

/// A short reason, without the URL (a query could carry something private).
fn describe(error: &reqwest::Error, path: &str) -> ClientError {
    let path = format!("/{}", path.trim_start_matches('/'));
    if error.is_timeout() {
        ClientError::Timeout(path)
    } else if error.is_connect() {
        let mut reason = String::from("connection failed");
        let mut source = std::error::Error::source(error);
        while let Some(inner) = source {
            reason = format!("connection failed: {inner}");
            source = inner.source();
        }
        ClientError::Unreachable(reason)
    } else if error.is_decode() || error.is_body() {
        ClientError::Decode {
            path,
            message: "the answer could not be read".into(),
        }
    } else {
        ClientError::Unreachable(format!("{path}: request failed"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_base_address_always_ends_in_a_slash() {
        let config = ClientConfig::new("https://lab.example.com/paapeos").unwrap();
        assert_eq!(config.base().as_str(), "https://lab.example.com/paapeos/");
        let client = Client::new(config).unwrap();
        assert_eq!(
            client.url("/api/v1/version").unwrap().as_str(),
            "https://lab.example.com/paapeos/api/v1/version"
        );
    }

    #[test]
    fn only_http_addresses_without_credentials_are_accepted() {
        assert!(ClientConfig::new("ftp://lab.example.com").is_err());
        assert!(ClientConfig::new("not a url").is_err());
        assert!(ClientConfig::new("https://user:pass@lab.example.com").is_err());
        assert!(ClientConfig::new("http://10.0.0.5:8080").is_ok());
    }

    #[test]
    fn the_token_never_shows_in_debug_output() {
        let config = ClientConfig::new("https://lab.example.com")
            .unwrap()
            .with_token("secret-token");
        assert!(!format!("{config:?}").contains("secret-token"));
        assert!(config.has_token());
        assert!(!ClientConfig::new("https://lab.example.com")
            .unwrap()
            .with_token("  ")
            .has_token());
    }

    #[test]
    fn an_invalid_ca_bundle_is_a_configuration_error() {
        let config = ClientConfig::new("https://lab.example.com")
            .unwrap()
            .extra_ca_pem(b"not a certificate".to_vec());
        assert_eq!(Client::new(config).unwrap_err().kind(), "config");
    }

    #[test]
    fn a_service_name_is_escaped_in_the_path() {
        assert_eq!(history_path("a b/c", 5), "api/v1/history/a%20b%2Fc?limit=5");
    }

    #[test]
    fn a_tool_result_joins_its_text_parts() {
        let result = json!({
            "content": [{"type": "text", "text": "one"}, {"type": "text", "text": "two"}],
            "structuredContent": {"a": 1},
            "isError": true,
        });
        let parsed = tool_result(&result);
        assert_eq!(parsed.text, "one\ntwo");
        assert_eq!(parsed.structured, Some(json!({"a": 1})));
        assert!(parsed.is_error);
    }
}
