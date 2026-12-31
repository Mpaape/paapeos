#![doc = include_str!("../README.md")]

mod actions;
pub mod approval;
mod apps;
mod commands;
mod comms;
mod error;
mod files;
mod games;
mod home;
mod messages;
mod network;
mod packages;
mod personal;
mod pool;
mod projects;
pub mod reports;
mod security;
mod studio;
mod study;
mod trouble;
mod types;
mod updates;

pub use actions::Called;
pub use commands::{Opened, Ran};
pub use error::ClientError;
pub use home::HomeActed;
pub use network::NetworkOutcome;
pub use pool::TaskQuery;
pub use reqwest::Url;
pub use security::HouseAuthority;
pub use trouble::Trouble;
pub use types::{RestartOutcome, RouteInfo, ToolInfo, ToolResult, Version, WhoAmI};

use paapeos_core::api::{
    Code, Infra, MachineLearning, Media, Monitoring, Network, Overview, Storage, Vault,
};
use paapeos_core::config::HostEntry;
use paapeos_core::model::{
    Agent, App, AuditEvent, HealthSample, Module, WorkloadKind, WorkloadRef,
};
use paapeos_core::presentation::i18n::Lang;
use paapeos_core::presentation::ui::Screen;
use paapeos_core::service::{AdapterInfo, ServiceStatus};
use paapeos_core::session::{
    ApplicationEntrance, ApplicationSignIn, CodeSignIn, DeviceAsking, DeviceAuthorization,
    DeviceCredential, DeviceInvitation, DeviceRefusal, DeviceRefusalBody, PasswordRefusalBody,
    PasswordSignIn, SessionList,
};
use paapeos_core::workload::{Diagnosis, WorkloadLogs};
use paapeos_core::Section;
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, ACCEPT_LANGUAGE, AUTHORIZATION};
use reqwest::{redirect, Method, StatusCode};
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// The MCP protocol revision this client asks for.
pub const MCP_PROTOCOL_VERSION: &str = "2025-06-18";

/// How long a download may take before the client gives up.
const DOWNLOAD_LIMIT: Duration = Duration::from_secs(24 * 3600);

/// How to reach a server.
#[derive(Clone)]
pub struct ClientConfig {
    base: Url,
    token: Option<String>,
    timeout: Duration,
    extra_ca_pem: Vec<Vec<u8>>,
    lang: Option<Lang>,
    system_proxy: bool,
    name: Option<&'static str>,
}

/// The header a client names itself with in the server's audit log.
pub const CLIENT_HEADER: &str = "x-paapeos-client";
/// The header that carries a caller's reason to the audit log.
pub const REASON_HEADER: &str = "x-paapeos-reason";

impl std::fmt::Debug for ClientConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClientConfig")
            .field("base", &self.base.as_str())
            .field("token", &self.token.as_ref().map(|_| "<redacted>"))
            .field("timeout", &self.timeout)
            .field("extra_ca_pem", &self.extra_ca_pem.len())
            .field("lang", &self.lang)
            .field("system_proxy", &self.system_proxy)
            .field("name", &self.name)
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
            name: None,
        })
    }

    /// Names this client in the server's audit log (`X-Paapeos-Client`);
    /// the server reads only `cli`, and reports anything else as the API.
    /// A label, never a permission.
    #[must_use]
    pub fn named(mut self, name: &'static str) -> ClientConfig {
        self.name = Some(name);
        self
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

/// A file on its way from the server ([`Client::start_download`]).
#[derive(Debug)]
pub struct Download {
    response: reqwest::Response,
    path: String,
    size: Option<u64>,
    read: u64,
}

impl Download {
    /// How many bytes the server said it sends.
    #[must_use]
    pub fn size(&self) -> Option<u64> {
        self.size
    }

    /// What the server says of the file in the header `name`.
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.response.headers().get(name)?.to_str().ok()
    }

    /// The next piece, or `None` at the end of the file.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; a file the server cut is one too, never a
    /// shorter file read as complete.
    pub async fn piece(&mut self) -> Result<Option<Vec<u8>>, ClientError> {
        let piece = self
            .response
            .chunk()
            .await
            .map_err(|error| describe(&error, &self.path))?;
        if let Some(piece) = piece {
            self.read += piece.len() as u64;
            return Ok(Some(piece.to_vec()));
        }
        if self.size.is_some_and(|size| size != self.read) {
            return Err(ClientError::Status {
                status: self.response.status().as_u16(),
                message: "the download was cut before its end".into(),
            });
        }
        Ok(None)
    }
}

/// A client for one server. Cheap to clone; clones share connections.
#[derive(Debug, Clone)]
pub struct Client {
    http: reqwest::Client,
    base: Url,
    next_id: std::sync::Arc<AtomicU64>,
    reason: Option<HeaderValue>,
    has_token: bool,
}

impl Client {
    /// Builds a client.
    ///
    /// # Errors
    ///
    /// [`ClientError::Config`] when a CA bundle is not valid PEM, the token
    /// cannot be sent in a header, or the TLS stack cannot start.
    pub fn new(config: ClientConfig) -> Result<Client, ClientError> {
        Client::build(config, true)
    }

    /// A client whose connections are `verified`, or prove nothing of who
    /// answers. Only [`Client::unverified_authority`] asks for the latter.
    fn build(config: ClientConfig, verified: bool) -> Result<Client, ClientError> {
        let has_token = config.has_token();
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
        if let Some(name) = config.name {
            headers.insert(CLIENT_HEADER, HeaderValue::from_static(name));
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
        if !verified {
            builder = builder.danger_accept_invalid_certs(true);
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
            reason: None,
            has_token,
        })
    }

    /// This client, sending `reason` with every request
    /// (`X-Paapeos-Reason`): the server writes it in the audit log of what
    /// the request changes, as untrusted text. Control characters become
    /// spaces; an empty reason sends none.
    #[must_use]
    pub fn with_reason(mut self, reason: &str) -> Client {
        let cleaned: String = reason
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        let cleaned = cleaned.trim();
        self.reason = (!cleaned.is_empty())
            .then(|| HeaderValue::from_bytes(cleaned.as_bytes()).ok())
            .flatten();
        self
    }

    /// The server's base address.
    #[must_use]
    pub fn base(&self) -> &Url {
        &self.base
    }

    /// Whether it was given a token to send.
    #[must_use]
    pub fn has_token(&self) -> bool {
        self.has_token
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
        self.send_with(method, path, body, None).await
    }

    /// [`Client::send`], with a time limit of its own for this request
    /// (a long poll waits longer than the configured limit).
    async fn send_with(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
        timeout: Option<Duration>,
    ) -> Result<(StatusCode, String), ClientError> {
        let mut request = self.http.request(method, self.url(path)?);
        if let Some(reason) = &self.reason {
            request = request.header(REASON_HEADER, reason.clone());
        }
        if let Some(body) = body {
            request = request.json(body);
        }
        if let Some(timeout) = timeout {
            request = request.timeout(timeout);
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

    /// Posts `fields` as a form (`application/x-www-form-urlencoded`) and
    /// returns the status and body of any answer.
    async fn send_form(
        &self,
        path: &str,
        fields: &[(&str, &str)],
    ) -> Result<(StatusCode, String), ClientError> {
        let response = self
            .http
            .post(self.url(path)?)
            .form(fields)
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
        self.text_with(method, path, body, None).await
    }

    /// [`Client::text`], with a time limit of its own for this request.
    async fn text_with(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
        timeout: Option<Duration>,
    ) -> Result<String, ClientError> {
        let (status, text) = self.send_with(method, path, body, timeout).await?;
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

    /// `GET` a path and return its body as bytes, with its media type.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`] for a status that is not a success.
    pub async fn bytes(&self, path: &str) -> Result<(String, Vec<u8>), ClientError> {
        let response = self
            .http
            .get(self.url(path)?)
            .send()
            .await
            .map_err(|error| describe(&error, path))?;
        let status = response.status();
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_string();
        let body = response
            .bytes()
            .await
            .map_err(|error| describe(&error, path))?;
        if status.is_success() {
            Ok((content_type, body.to_vec()))
        } else {
            Err(ClientError::from_status(
                status.as_u16(),
                path,
                &String::from_utf8_lossy(&body),
            ))
        }
    }

    /// `GET` a path and write its body to `out` a piece at a time as it
    /// arrives, never held whole, for as long as a day. Returns how many
    /// bytes were written; a download the server cut is an error, never a
    /// shorter file read as complete.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; [`ClientError::Config`] when `out` cannot be
    /// written.
    pub async fn download(
        &self,
        path: &str,
        out: &mut (dyn std::io::Write + Send),
    ) -> Result<u64, ClientError> {
        let mut download = self.start_download(path).await?;
        while let Some(piece) = download.piece().await? {
            out.write_all(&piece)
                .map_err(|error| ClientError::Config(format!("cannot write the file: {error}")))?;
        }
        Ok(download.read)
    }

    /// `GET` a path as a file, whose pieces are then read one by one
    /// ([`Download::piece`]), for as long as a day. A redirect is not
    /// followed: it would take the credential elsewhere.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn start_download(&self, path: &str) -> Result<Download, ClientError> {
        self.start_range(path, None).await
    }

    /// [`start_download`](Self::start_download), only of what the `Range`
    /// header `range` names.
    pub(crate) async fn start_range(
        &self,
        path: &str,
        range: Option<&str>,
    ) -> Result<Download, ClientError> {
        let mut request = self.http.get(self.url(path)?).timeout(DOWNLOAD_LIMIT);
        if let Some(range) = range {
            request = request.header("range", range);
        }
        let response = request
            .send()
            .await
            .map_err(|error| describe(&error, path))?;
        let status = response.status();
        if !status.is_success() {
            let text = response.text().await.unwrap_or_default();
            return Err(ClientError::from_status(status.as_u16(), path, &text));
        }
        Ok(Download {
            size: response.content_length(),
            path: path.to_string(),
            response,
            read: 0,
        })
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

    /// `GET /api/v1/version`, checked against this client: the server must
    /// speak the same major version of the contract, and serve a client of
    /// this version in full (ADR 21). An older server that announces
    /// neither is taken as compatible.
    ///
    /// # Errors
    ///
    /// [`ClientError::Incompatible`] when it does not; any other
    /// [`ClientError`] from asking.
    pub async fn compatibility(&self) -> Result<Version, ClientError> {
        let server = self.version().await?;
        check_compatible(&server, env!("CARGO_PKG_VERSION"))?;
        Ok(server)
    }

    /// [`Client::compatibility`], and the server announces `feature` (one
    /// of [`paapeos_core::contract::feature`]). Clients decide by feature,
    /// not by version number.
    ///
    /// # Errors
    ///
    /// [`ClientError::Incompatible`] when the server is not compatible or
    /// lacks the feature; any other [`ClientError`] from asking.
    pub async fn require(&self, feature: &str) -> Result<Version, ClientError> {
        let server = self.compatibility().await?;
        if server.has(feature) {
            Ok(server)
        } else {
            Err(ClientError::Incompatible {
                reason: format!(
                    "the server (paapeos {}) does not offer `{feature}`; upgrade the server",
                    server.version
                ),
                server: server.version,
            })
        }
    }

    /// `GET /api/v1/schema`: the JSON Schema of the public types, after
    /// checking the server offers it.
    ///
    /// # Errors
    ///
    /// [`ClientError::Incompatible`] for a server without the schema; any
    /// other [`ClientError`].
    pub async fn schema(&self) -> Result<Value, ClientError> {
        self.require(paapeos_core::contract::feature::SCHEMA)
            .await?;
        self.get_json("api/v1/schema").await
    }

    /// `GET /api/v1/docs/{slug}`: one reference page of the server, as
    /// Markdown.
    ///
    /// # Errors
    ///
    /// [`ClientError::NotFound`] for a page it does not have; any other
    /// [`ClientError`].
    pub async fn doc(&self, slug: &str) -> Result<String, ClientError> {
        let path = format!("api/v1/docs/{}", apps::encode(slug));
        self.text(Method::GET, &path, None).await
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

    /// `GET /api/v1/audit?limit=&actor=&action=&target=&since=&outcome=`:
    /// the events `filter` lets through, newest first.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn audit_filtered(
        &self,
        limit: usize,
        filter: &paapeos_core::model::AuditFilter,
    ) -> Result<Section<Vec<AuditEvent>>, ClientError> {
        let mut path = format!("api/v1/audit?limit={limit}");
        let fields = [
            ("actor", &filter.actor),
            ("action", &filter.action),
            ("target", &filter.target),
            ("since", &filter.since),
            ("outcome", &filter.outcome),
        ];
        for (name, value) in fields {
            if let Some(value) = value.as_deref().filter(|value| !value.is_empty()) {
                path.push_str(&format!("&{name}={}", escape_segment(value)));
            }
        }
        self.get(&path).await
    }

    /// `GET /api/v1/credentials`: the credentials of programs, newest
    /// first; never a token. Operators only.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; [`ClientError::Status`] 403 for anyone but an
    /// operator.
    pub async fn credentials(
        &self,
    ) -> Result<Vec<paapeos_core::credentials::CredentialInfo>, ClientError> {
        #[derive(serde::Deserialize)]
        struct List {
            credentials: Vec<paapeos_core::credentials::CredentialInfo>,
        }
        let list: List = self.get("api/v1/credentials").await?;
        Ok(list.credentials)
    }

    /// `POST /api/v1/credentials`: issues a credential for a program. The
    /// answer holds its token, this once.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; [`ClientError::Status`] with the server's
    /// sentence when it refuses (400, 403, 409).
    pub async fn issue_credential(
        &self,
        request: &paapeos_core::credentials::NewCredential,
    ) -> Result<paapeos_core::credentials::IssuedCredential, ClientError> {
        let path = "api/v1/credentials";
        let body = serde_json::to_value(request)
            .map_err(|error| ClientError::Config(error.to_string()))?;
        let text = self.text(Method::POST, path, Some(&body)).await?;
        decode(path, &text)
    }

    /// `DELETE /api/v1/credentials/{id}`: revokes a credential; its next
    /// request is refused. Returns the audit event.
    ///
    /// # Errors
    ///
    /// [`ClientError::NotFound`] for no such credential, and any other
    /// [`ClientError`].
    pub async fn revoke_credential(&self, id: &str) -> Result<AuditEvent, ClientError> {
        let path = format!("api/v1/credentials/{}", escape_segment(id));
        let text = self.text(Method::DELETE, &path, None).await?;
        decode(&path, &text)
    }

    /// `GET /api/v1/sessions`: the browsers signed in that this token may
    /// see (all of them for an operator). Never a secret.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; [`ClientError::Unauthorized`] without a token.
    pub async fn sessions(&self) -> Result<SessionList, ClientError> {
        self.get("api/v1/sessions").await
    }

    /// Issue a single-use invitation. Treat the returned URL as a secret.
    ///
    /// # Errors
    ///
    /// Returns a [`ClientError`] if the request fails or is refused.
    pub async fn invite_device(
        &self,
        name: &str,
        role: paapeos_core::model::Role,
    ) -> Result<DeviceInvitation, ClientError> {
        let body = json!({"name":name,"role":role});
        self.send_json(Method::POST, "api/v1/device/invite", Some(&body))
            .await
    }

    /// Issue a single-use invitation for the person `name` of the roster,
    /// with the caller's personal operator token: the device that redeems it
    /// signs in as them (ADR 44).
    ///
    /// # Errors
    ///
    /// Returns a [`ClientError`] if the request fails or is refused.
    pub async fn invite_person(&self, name: &str) -> Result<DeviceInvitation, ClientError> {
        let body = json!({ "person": name });
        self.send_json(Method::POST, "api/v1/device/invite", Some(&body))
            .await
    }

    /// Exchange the ticket from an invitation for a native device bearer.
    ///
    /// # Errors
    ///
    /// Returns a [`ClientError`] if the ticket expired, was used or the request fails.
    pub async fn enrol_device(&self, ticket: &str) -> Result<DeviceCredential, ClientError> {
        let body = json!({"ticket":ticket});
        self.send_json(Method::POST, "api/v1/device/enrol", Some(&body))
            .await
    }

    /// What waits with the short code `code` (what asks, from where and
    /// when), to show before approving it, with the caller's personal token.
    ///
    /// # Errors
    ///
    /// [`ClientError::NotFound`] when nothing waits with that code, and any
    /// other [`ClientError`].
    pub async fn lookup_device(&self, code: &str) -> Result<DeviceAsking, ClientError> {
        let body = json!({"code":code});
        self.send_json(Method::POST, "api/v1/device/lookup", Some(&body))
            .await
    }

    /// Approve a pending device with the caller's personal token.
    ///
    /// # Errors
    ///
    /// Returns a [`ClientError`] if the request fails or is refused.
    pub async fn approve_device(
        &self,
        code: &str,
        role: Option<paapeos_core::model::Role>,
        remember: bool,
        name: Option<&str>,
    ) -> Result<Value, ClientError> {
        let body = json!({"code":code, "role":role, "remember":remember, "name":name});
        self.send_json(Method::POST, "api/v1/device/approve", Some(&body))
            .await
    }

    /// Lets a pending device in for `person`, a person of the roster, with
    /// the caller's personal token as their proof (ADR 44): the device signs
    /// in as that person, with their role.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; a refusal when the token is no operator's
    /// personal token or nothing waits with `code`.
    pub async fn admit_device(
        &self,
        code: &str,
        person: &str,
        remember: bool,
    ) -> Result<Value, ClientError> {
        let body = json!({"code": code, "person": person, "remember": remember});
        self.send_json(Method::POST, "api/v1/device/approve", Some(&body))
            .await
    }

    /// `DELETE /api/v1/sessions/{id}`: signs one browser out. Returns the
    /// audit event the server recorded.
    ///
    /// # Errors
    ///
    /// [`ClientError::NotFound`] for a session that does not exist or that
    /// this token may not see, and any other [`ClientError`].
    pub async fn revoke_session(&self, id: &str) -> Result<AuditEvent, ClientError> {
        let path = format!("api/v1/sessions/{}", escape_segment(id));
        let text = self.text(Method::DELETE, &path, None).await?;
        decode(&path, &text)
    }

    /// `POST /api/v1/device/code`: asks to sign in from another device
    /// (RFC 8628). `device_name` is how the approval screen names this
    /// device, such as `laptop`. Needs no token.
    ///
    /// # Errors
    ///
    /// [`ClientError::NotFound`] from a server without device sign-in
    /// (before 0.10); [`ClientError::Status`] with the server's sentence
    /// when it refuses (429: too many requests, 503: not available); any
    /// other [`ClientError`].
    pub async fn device_code(&self, device_name: &str) -> Result<DeviceAuthorization, ClientError> {
        self.device_code_for(device_name, "").await
    }

    /// [`Client::device_code`] for the person who calls themselves `person`,
    /// as typed on the device. A name proves nothing: whoever approves decides
    /// who the device is let in for. A server older than it ignores it.
    ///
    /// # Errors
    ///
    /// As [`Client::device_code`].
    pub async fn device_code_for(
        &self,
        device_name: &str,
        person: &str,
    ) -> Result<DeviceAuthorization, ClientError> {
        let path = "api/v1/device/code";
        let mut fields = vec![("client_id", "paapeos-cli"), ("device_name", device_name)];
        if !person.is_empty() {
            fields.push(("name", person));
        }
        let (status, text) = self.send_form(path, &fields).await?;
        if status.is_success() {
            return decode(path, &text);
        }
        Err(ClientError::from_status(status.as_u16(), path, &text))
    }

    /// `POST /api/v1/session/password`: a credential of this program's own
    /// for the person whose name and password these are (ADR 89). Offer it
    /// only to a server that announces
    /// [`PASSWORD`](paapeos_core::contract::feature::PASSWORD) in
    /// [`Client::version`], which is public.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`] for an answer that is neither a credential nor a
    /// refusal.
    pub async fn sign_in_with_password(
        &self,
        ask: &PasswordSignIn,
    ) -> Result<PasswordAnswer, ClientError> {
        self.sign_in("api/v1/session/password", ask).await
    }

    /// `POST /api/v1/session/code`: the second step of a sign-in that was
    /// refused with
    /// [`PasswordRefusal::SecondFactor`](paapeos_core::session::PasswordRefusal::SecondFactor)
    /// (ADR 90): the ticket of that answer, and the code that the person
    /// reads in their authenticator app, or a recovery code.
    ///
    /// # Errors
    ///
    /// As [`Client::sign_in_with_password`].
    pub async fn sign_in_with_code(&self, ask: &CodeSignIn) -> Result<PasswordAnswer, ClientError> {
        self.sign_in("api/v1/session/code", ask).await
    }

    /// `POST /api/v1/session/application`: where the window of an application
    /// behind the reverse proxy goes on to, when that application sent it to
    /// sign in (ADR 85). Only a person's own device is answered.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]: a refusal, an application that this server does
    /// not know, or a server older than the route.
    pub async fn enter_application(
        &self,
        ask: &ApplicationSignIn,
    ) -> Result<ApplicationEntrance, ClientError> {
        let path = "api/v1/session/application";
        let body = serde_json::to_value(ask)
            .map_err(|error| ClientError::Config(format!("the page cannot be sent: {error}")))?;
        let text = self.text(Method::POST, path, Some(&body)).await?;
        decode(path, &text)
    }

    async fn sign_in(
        &self,
        path: &'static str,
        ask: &impl Serialize,
    ) -> Result<PasswordAnswer, ClientError> {
        let body = serde_json::to_value(ask)
            .map_err(|error| ClientError::Config(format!("the sign-in cannot be sent: {error}")))?;
        let (status, text) = self.send(Method::POST, path, Some(&body)).await?;
        if status.is_success() {
            return decode(path, &text).map(PasswordAnswer::SignedIn);
        }
        match serde_json::from_str::<PasswordRefusalBody>(&text) {
            Ok(body) => Ok(PasswordAnswer::Refused(body)),
            Err(_) => Err(ClientError::from_status(status.as_u16(), path, &text)),
        }
    }

    /// `POST /api/v1/device/token`: one poll for the credential of a device
    /// that asked with [`Client::device_code`]. Wait
    /// [`DeviceAuthorization::interval`] seconds between polls, five more
    /// after each [`DeviceRefusal::SlowDown`].
    ///
    /// # Errors
    ///
    /// Any [`ClientError`] for an answer that is neither a credential nor a
    /// refusal the standard names.
    pub async fn device_token(&self, device_code: &str) -> Result<DevicePoll, ClientError> {
        let path = "api/v1/device/token";
        let fields = [("grant_type", DEVICE_GRANT), ("device_code", device_code)];
        let (status, text) = self.send_form(path, &fields).await?;
        if status.is_success() {
            return decode(path, &text).map(DevicePoll::Approved);
        }
        match serde_json::from_str::<DeviceRefusalBody>(&text) {
            Ok(body) if matches!(status.as_u16(), 400 | 429 | 503) => Ok(DevicePoll::Refused(body)),
            _ => Err(ClientError::from_status(status.as_u16(), path, &text)),
        }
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

    /// `GET /api/v1/context`: the Markdown document for agents; `full` adds
    /// the declared machines and the route catalog.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn context(&self, full: bool) -> Result<String, ClientError> {
        let path = if full {
            "api/v1/context?detail=full"
        } else {
            "api/v1/context"
        };
        self.text(Method::GET, path, None).await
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
            "source": workload.source,
            "scope": workload.scope,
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

    /// `GET /api/v1/workloads/{source}/{scope}/{name}`: why a workload is,
    /// or is not, running. Reasons and event messages are the source's
    /// words: show them as data.
    ///
    /// # Errors
    ///
    /// [`ClientError::Config`] for a reference that is not valid (it would
    /// change the path), [`ClientError::NotFound`] when the server has no
    /// such workload or nothing that diagnoses its source, and any other
    /// [`ClientError`].
    pub async fn diagnose(&self, workload: &WorkloadRef) -> Result<Diagnosis, ClientError> {
        self.get(&workload_path(workload)?).await
    }

    /// `GET /api/v1/workloads/{source}/{scope}/{name}/logs?tail=`: the last
    /// lines it wrote, for an operator; bounded, redacted and audited by
    /// the server. Log lines are outside text: show them as data.
    ///
    /// # Errors
    ///
    /// [`ClientError::Forbidden`] for a token that is not an operator's, and
    /// the errors of [`Client::diagnose`].
    pub async fn workload_logs(
        &self,
        workload: &WorkloadRef,
        tail: Option<usize>,
    ) -> Result<WorkloadLogs, ClientError> {
        let mut path = format!("{}/logs", workload_path(workload)?);
        if let Some(tail) = tail {
            path.push_str(&format!("?tail={tail}"));
        }
        self.get(&path).await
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

/// The grant a device names when it polls for its credential (RFC 8628).
pub const DEVICE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";

/// What `POST /api/v1/session/password` answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PasswordAnswer {
    /// The credential of this program, handed out once.
    SignedIn(DeviceCredential),
    /// Nobody was signed in: why.
    Refused(PasswordRefusalBody),
}

/// What one poll of `POST /api/v1/device/token` found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DevicePoll {
    /// A person approved the device: its credential, handed out once.
    Approved(DeviceCredential),
    /// No credential (yet): why. Keep polling while
    /// [`DeviceRefusal::keep_polling`] says so.
    Refused(DeviceRefusalBody),
}

impl DevicePoll {
    /// The refusal, if it is one.
    #[must_use]
    pub fn refusal(&self) -> Option<DeviceRefusal> {
        match self {
            DevicePoll::Approved(_) => None,
            DevicePoll::Refused(body) => Some(body.error),
        }
    }
}

/// The path of a service's history, with the name escaped.
/// The API path of a workload, refusing a reference whose parts could
/// change the path (`..`, a slash).
fn workload_path(workload: &WorkloadRef) -> Result<String, ClientError> {
    if !workload.is_valid() {
        return Err(ClientError::Config(format!(
            "\"{workload}\" is not a valid source/scope/name"
        )));
    }
    Ok(format!(
        "api/v1/workloads/{}/{}/{}",
        escape_segment(&workload.source),
        escape_segment(&workload.scope),
        escape_segment(&workload.name)
    ))
}

fn history_path(service: &str, limit: usize) -> String {
    format!("api/v1/history/{}?limit={limit}", escape_segment(service))
}

/// Percent-escapes everything but unreserved characters, for one path
/// segment.
fn escape_segment(text: &str) -> String {
    let mut escaped = String::new();
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                escaped.push(byte as char);
            }
            _ => escaped.push_str(&format!("%{byte:02X}")),
        }
    }
    escaped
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
pub(crate) fn describe(error: &reqwest::Error, path: &str) -> ClientError {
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

/// Whether a client at `client_version` can work with `server`: the same
/// major version of the contract, and not older than the server's
/// `min_client`.
///
/// # Errors
///
/// [`ClientError::Incompatible`], with the reason, when it cannot.
pub fn check_compatible(server: &Version, client_version: &str) -> Result<(), ClientError> {
    use paapeos_core::apps::Version as Semver;
    let incompatible = |reason: String| ClientError::Incompatible {
        server: server.version.clone(),
        reason,
    };
    if server.api != paapeos_core::contract::API {
        return Err(incompatible(format!(
            "the server speaks API v{} and this client v{}; use a client of the same major version",
            server.api,
            paapeos_core::contract::API
        )));
    }
    if let Some(min_client) = &server.min_client {
        let (Ok(needed), Ok(own)) = (
            min_client.parse::<Semver>(),
            client_version.parse::<Semver>(),
        ) else {
            return Err(incompatible(format!(
                "the server asks for clients from {min_client}, which this client cannot compare with {client_version}"
            )));
        };
        if own < needed {
            return Err(incompatible(format!(
                "the server serves clients from {min_client} and this one is {client_version}; upgrade the client"
            )));
        }
    }
    Ok(())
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
        assert_eq!(escape_segment("../x"), "..%2Fx");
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
