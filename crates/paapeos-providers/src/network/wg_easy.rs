//! A WireGuard tunnel into the lab managed by wg-easy, through its HTTP API.
//!
//! wg-easy says its API is not yet stable nor documented and points to its
//! server's routes; this adapter was written from those routes at the
//! v15.5.0 release (`src/server/api/client/...`) and the page
//! wg-easy.github.io/wg-easy/latest/advanced/api. wg-easy 14 had another API
//! (`/api/wireguard/client`) and is not supported.
//!
//! - every call sends HTTP Basic with a user of the web interface
//!   (`options.username`, its password in `token_file`); a user with
//!   two-factor sign-in cannot use the API;
//! - `GET /api/client` lists the devices (`id`, `name`, `ipv4Address`,
//!   `ipv6Address`, `enabled`, `latestHandshakeAt`);
//! - `POST /api/client` `{name, expiresAt: null}` answers `clientId`, and
//!   `GET /api/client/{id}/configuration` the device's configuration file,
//!   with its private key: given back once and never kept;
//! - `DELETE /api/client/{id}` takes a device out, and answers success for
//!   one that is not there too, so the list is read first.
//!
//! The address devices dial is `options.endpoint` (`host:port`, the
//! server's WireGuard port); without it, the host of `url` on port 51820.

use crate::http::{base, expect, json, secret, status_error, text};
use crate::network::{resolve, send};
use async_trait::async_trait;
use paapeos_core::model::time;
use paapeos_core::network::access::{ConfigFormat, Endpoint};
use paapeos_core::network::{AccessKind, AccessPath, Enrolment, Peer};
use paapeos_core::ports::{ProviderError, ProviderResult};
use reqwest::{Client, RequestBuilder};
use serde_json::{json, Value};
use std::path::PathBuf;

const PROVIDER: &str = "wg-easy";
/// WireGuard's usual port.
const WIREGUARD_PORT: u16 = 51820;
/// A peer that shook hands this recently is connected: WireGuard renews
/// its session every two minutes while traffic flows.
const ONLINE_SECONDS: u64 = 180;
/// The largest configuration file read.
const CONFIG_MAX: usize = 16 * 1024;

/// The user and password file to sign in with.
#[derive(Debug, Clone)]
pub struct Login {
    /// A user of the web interface.
    pub username: String,
    /// The file that holds its password.
    pub password_file: PathBuf,
}

/// A wg-easy server.
pub struct WgEasy {
    client: Client,
    url: String,
    endpoint: Option<String>,
    login: Login,
}

impl WgEasy {
    /// A server at `url`, whose tunnel devices dial at `endpoint`.
    pub fn new(client: Client, url: &str, endpoint: Option<String>, login: Login) -> WgEasy {
        WgEasy {
            client,
            url: base(url),
            endpoint,
            login,
        }
    }

    async fn auth(&self, request: RequestBuilder) -> ProviderResult<RequestBuilder> {
        let password = secret(&self.login.password_file, "wg-easy password").await?;
        Ok(request.basic_auth(&self.login.username, Some(password)))
    }

    /// Deletes client `id`; wg-easy says it did even when there is none.
    async fn delete(&self, id: &str) -> ProviderResult<()> {
        let request = self
            .auth(self.client.delete(format!("{}/api/client/{id}", self.url)))
            .await?;
        send(request, PROVIDER).await
    }

    /// The configuration file of client `id`, read whole but bounded.
    async fn configuration(&self, id: &str) -> ProviderResult<String> {
        let request = self
            .auth(
                self.client
                    .get(format!("{}/api/client/{id}/configuration", self.url)),
            )
            .await?;
        let response = request
            .send()
            .await
            .map_err(|_| ProviderError::Unreachable(format!("{PROVIDER}: connection failed")))?;
        if !response.status().is_success() {
            return Err(status_error(PROVIDER, response.status().as_u16()));
        }
        let body = crate::http::capped_body(response, PROVIDER, CONFIG_MAX).await?;
        let config = String::from_utf8(body).map_err(|_| {
            ProviderError::Invalid(format!("{PROVIDER}: the configuration is not text"))
        })?;
        if !config.contains("[Interface]") {
            return Err(ProviderError::Invalid(format!(
                "{PROVIDER}: the configuration is not a WireGuard file"
            )));
        }
        Ok(config)
    }
}

/// Reads `GET /api/client`.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when the body is not a list.
pub fn parse_clients(body: &Value, now: u64) -> ProviderResult<Vec<Peer>> {
    Ok(expect(Some(body), PROVIDER, "client")?
        .iter()
        .filter_map(|client| {
            let id = match client.get("id")? {
                Value::Number(number) => number.to_string(),
                Value::String(text) => text.clone(),
                _ => return None,
            };
            let last_seen = text(client, "/latestHandshakeAt").and_then(|at| time::unix(&at));
            Some(Peer {
                name: text(client, "/name").unwrap_or_else(|| id.clone()),
                id,
                owner: None,
                addresses: ["/ipv4Address", "/ipv6Address", "/address"]
                    .iter()
                    .filter_map(|pointer| text(client, pointer))
                    .collect(),
                online: Some(last_seen.is_some_and(|at| now.saturating_sub(at) <= ONLINE_SECONDS)),
                last_seen,
                enabled: client
                    .get("enabled")
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
                key_expiry: None,
                routes: None,
            })
        })
        .collect())
}

#[async_trait]
impl AccessPath for WgEasy {
    fn kind(&self) -> AccessKind {
        AccessKind::Tunnel
    }

    async fn peers(&self) -> ProviderResult<Vec<Peer>> {
        let request = self
            .auth(self.client.get(format!("{}/api/client", self.url)))
            .await?;
        parse_clients(&json(request, PROVIDER).await?, time::now_unix())
    }

    async fn endpoint(&self) -> ProviderResult<Option<Endpoint>> {
        Ok(resolve(
            self.endpoint.as_deref().unwrap_or(&self.url),
            WIREGUARD_PORT,
        )
        .await)
    }

    async fn enrol(&self, device: &str) -> ProviderResult<Enrolment> {
        let request = self
            .auth(
                self.client
                    .post(format!("{}/api/client", self.url))
                    .json(&json!({ "name": device, "expiresAt": null })),
            )
            .await?;
        let created = json(request, PROVIDER).await?;
        let id = match created.get("clientId") {
            Some(Value::Number(number)) => number.to_string(),
            _ => {
                return Err(ProviderError::Invalid(format!(
                    "{PROVIDER}: unexpected response, no clientId"
                )))
            }
        };
        match self.configuration(&id).await {
            Ok(config) => Ok(Enrolment {
                device: device.to_string(),
                peer: Some(id),
                format: ConfigFormat::WireguardFile,
                config,
                expires: None,
            }),
            Err(error) => {
                // A device nobody can configure is only a hole: take it out.
                let _ = self.delete(&id).await;
                Err(error)
            }
        }
    }

    async fn revoke(&self, peer: &str) -> ProviderResult<()> {
        if !self.peers().await?.iter().any(|known| known.id == peer) {
            return Err(ProviderError::NotFound(format!(
                "{PROVIDER}: no device with id {peer}"
            )));
        }
        self.delete(peer).await
    }
}
