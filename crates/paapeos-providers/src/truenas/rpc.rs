//! JSON-RPC 2.0 over a WebSocket, as `TrueNAS` speaks it on `/api/current`
//! (25.04 or newer). One connection per reading: connect, sign in with an
//! API key, ask, close. Every step has a deadline and every message a limit.

use crate::comms::roots;
use crate::http::{secret, status_error, HttpSettings};
use futures::{SinkExt, StreamExt};
use paapeos_core::ports::{ProviderError, ProviderResult};
use serde_json::{json, Value};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio_rustls::client::TlsStream;
use tokio_rustls::{rustls, TlsConnector};
use tokio_tungstenite::tungstenite::error::CapacityError;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::{Error, Message};
use tokio_tungstenite::{client_async_with_config, WebSocketStream};
use url::{Host, Url};

/// The longest message read from the NAS.
pub(super) const MAX_MESSAGE: usize = 4 << 20;

/// Where one `TrueNAS` answers and how paapeOS signs in there.
pub(super) struct Endpoint {
    /// The name or address connected to, which the certificate must name.
    host: String,
    port: u16,
    /// `wss://.../api/current`.
    address: String,
    username: String,
    token_file: PathBuf,
    tls: TlsConnector,
    timeout: Duration,
}

impl Endpoint {
    /// Refuses anything but `https://` here, before any connection: the
    /// server revokes an API key it receives without TLS.
    pub(super) fn new(
        url: &str,
        username: String,
        token_file: PathBuf,
        ca_file: Option<&Path>,
        http: &HttpSettings,
    ) -> Result<Endpoint, String> {
        let parsed = Url::parse(url).map_err(|error| format!("invalid url: {error}"))?;
        if parsed.scheme() != "https" {
            return Err(
                "url must start with https://: TrueNAS revokes an API key sent without TLS".into(),
            );
        }
        let host = match parsed.host() {
            Some(Host::Domain(name)) => name.to_string(),
            Some(Host::Ipv4(ip)) => ip.to_string(),
            Some(Host::Ipv6(ip)) => ip.to_string(),
            None => return Err("url has no host".into()),
        };
        let port = parsed.port_or_known_default().unwrap_or(443);
        let address = format!(
            "wss://{}:{port}{}/api/current",
            parsed.host_str().unwrap_or_default(),
            parsed.path().trim_end_matches('/')
        );
        // ring, as the HTTP client and the SMTP channel use.
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let tls = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|error| format!("TLS: {error}"))?
            .with_root_certificates(roots(http, ca_file)?)
            .with_no_client_auth();
        Ok(Endpoint {
            host,
            port,
            address,
            username,
            token_file,
            tls: TlsConnector::from(Arc::new(tls)),
            timeout: Duration::from_secs(http.timeout_seconds.max(1)),
        })
    }

    pub(super) fn host(&self) -> &str {
        &self.host
    }

    /// The host and port, as a machine's address.
    pub(super) fn instance(&self) -> String {
        if self.host.contains(':') {
            format!("[{}]:{}", self.host, self.port)
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }

    /// Connects and signs in with the API key.
    pub(super) async fn sign_in(&self) -> ProviderResult<Session> {
        let key = secret(&self.token_file, "truenas API key").await?;
        if key.is_empty() {
            return Err(ProviderError::Invalid(
                "truenas: the API key file is empty".into(),
            ));
        }
        let socket = within(self.timeout, self.connect()).await?;
        let mut session = Session {
            socket,
            sent: 0,
            timeout: self.timeout,
        };
        let login = json!([{
            "mechanism": "API_KEY_PLAIN",
            "username": self.username,
            "api_key": key,
        }]);
        let answer = session.call("auth.login_ex", login).await?;
        let refused = |why: &str| Err(ProviderError::Unauthorized(format!("truenas: {why}")));
        match answer.get("response_type").and_then(Value::as_str) {
            Some("SUCCESS") => Ok(session),
            Some("AUTH_ERR") => refused("the user name or the API key was refused"),
            Some("EXPIRED") => refused("the API key or the account has expired"),
            Some("OTP_REQUIRED") => refused(
                "the sign-in asks for a one-time code; use a user without two-factor authentication",
            ),
            Some("DENIED") => refused("this user may not sign in with an API key"),
            _ => Err(ProviderError::Invalid(
                "truenas: unexpected answer to the sign-in".into(),
            )),
        }
    }

    async fn connect(&self) -> ProviderResult<Socket> {
        let unreachable = |error: std::io::Error| {
            ProviderError::Unreachable(format!("truenas: connection failed: {error}"))
        };
        let tcp = TcpStream::connect((self.host.as_str(), self.port))
            .await
            .map_err(unreachable)?;
        let name = rustls_pki_types::ServerName::try_from(self.host.clone())
            .map_err(|_| ProviderError::Invalid("truenas: the host name is not valid".into()))?;
        let tls = self.tls.connect(name, tcp).await.map_err(unreachable)?;
        let limits = WebSocketConfig::default()
            .max_message_size(Some(MAX_MESSAGE))
            .max_frame_size(Some(MAX_MESSAGE));
        let (socket, _) = client_async_with_config(self.address.as_str(), tls, Some(limits))
            .await
            .map_err(|error| match error {
                Error::Http(response) => status_error("truenas", response.status().as_u16()),
                other => broken(other),
            })?;
        Ok(socket)
    }
}

type Socket = WebSocketStream<TlsStream<TcpStream>>;

/// A signed-in connection.
pub(super) struct Session {
    socket: Socket,
    /// Requests sent, which numbers the next one.
    sent: u64,
    timeout: Duration,
}

impl Session {
    /// Calls `method` and waits for the answer with the same id: the server
    /// may send events in between.
    pub(super) async fn call(&mut self, method: &str, params: Value) -> ProviderResult<Value> {
        self.sent += 1;
        let id = self.sent;
        let request = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        let socket = &mut self.socket;
        within(self.timeout, async {
            socket
                .send(Message::text(request.to_string()))
                .await
                .map_err(broken)?;
            while let Some(message) = socket.next().await {
                // Pings are answered by the library; a close ends the stream.
                let Message::Text(text) = message.map_err(broken)? else {
                    continue;
                };
                let mut answer: Value = serde_json::from_str(&text).map_err(|_| {
                    ProviderError::Invalid("truenas: response is not valid JSON".into())
                })?;
                if answer.get("id").and_then(Value::as_u64) != Some(id) {
                    continue;
                }
                if let Some(error) = answer.get("error") {
                    return Err(failed(method, error));
                }
                return answer.get_mut("result").map(Value::take).ok_or_else(|| {
                    ProviderError::Invalid(format!("truenas: {method} answered without a result"))
                });
            }
            Err(ProviderError::Unreachable(
                "truenas: the connection closed before the answer".into(),
            ))
        })
        .await
    }

    /// Says goodbye; the reading is complete whether or not the NAS hears it.
    pub(super) async fn close(mut self) {
        let _ = tokio::time::timeout(self.timeout, self.socket.close(None)).await;
    }
}

async fn within<T>(
    limit: Duration,
    step: impl Future<Output = ProviderResult<T>>,
) -> ProviderResult<T> {
    tokio::time::timeout(limit, step)
        .await
        .map_err(|_| ProviderError::Timeout("truenas: timed out".into()))?
}

fn broken(error: Error) -> ProviderError {
    match error {
        Error::Capacity(CapacityError::MessageTooLong { .. }) => ProviderError::Invalid(format!(
            "truenas: the answer is longer than {MAX_MESSAGE} bytes"
        )),
        other => ProviderError::Unreachable(format!("truenas: {other}")),
    }
}

/// The role that grants each method read here.
fn role(method: &str) -> &'static str {
    match method {
        "pool.query" => "POOL_READ",
        "disk.query" => "DISK_READ",
        "disk.temperatures" => "REPORTING_READ",
        "alert.list" => "ALERT_LIST_READ",
        _ => "READONLY_ADMIN",
    }
}

/// The error of a call the server answered with an `error` object. Its
/// reason and trace are not repeated: only the method and the error's name.
fn failed(method: &str, error: &Value) -> ProviderError {
    let code = error
        .get("code")
        .and_then(Value::as_i64)
        .unwrap_or_default();
    let name: String = error
        .pointer("/data/errname")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .take(32)
        .collect();
    if name == "EACCES" || name == "EPERM" {
        return ProviderError::Unauthorized(format!(
            "truenas: the user may not call {method}; it needs the role {}",
            role(method)
        ));
    }
    if code == -32601 {
        return ProviderError::Unsupported(format!("truenas: this version has no {method}"));
    }
    let what = if name.is_empty() {
        format!("code {code}")
    } else {
        name
    };
    ProviderError::Unreachable(format!("truenas: {method} failed ({what})"))
}
