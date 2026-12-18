//! A mesh way into the lab served by Tailscale's own coordination service,
//! through the Tailscale API v2, **read only**.
//!
//! Written from the OpenAPI description served at
//! `https://api.tailscale.com/api/v2?outputOpenapiSchema=true` (version
//! `v2`, read in December 2026) and tailscale.com/kb/1215/oauth-clients.
//! Tailscale says the endpoints are stable and the description itself may
//! change.
//!
//! - every call sends `Authorization: Bearer <token>`: an API access token
//!   (`tskey-api-...`, `token_file`), or, with `options.oauth_client_id`,
//!   a short-lived token made from an OAuth client whose secret is in
//!   `token_file` (`POST /oauth/token` `client_id`, `client_secret`;
//!   answers `access_token` and `expires_in`, one hour), kept until a few
//!   minutes before it ends;
//! - `GET /tailnet/{tailnet}/devices?fields=all` lists the devices
//!   (`nodeId`, `hostname`, `user`, `tags`, `addresses`, `authorized`,
//!   `connectedToControl`, `lastSeen`, `keyExpiryDisabled`, `expires`,
//!   `advertisedRoutes`, `enabledRoutes`); `{tailnet}` is `-`, the
//!   credential's own tailnet, unless `options.tailnet` names one;
//! - `GET /tailnet/{tailnet}/keys` lists the keys the credential may see
//!   (`id`, `keyType`, `description`, `created`, `expires`); an entry with
//!   no `keyType` and no `created`, as older answers gave, is read again
//!   with `GET /tailnet/{tailnet}/keys/{id}`.
//!
//! Funnel and Serve are set on each device and the API does not report
//! them, so this adapter cannot say what they publish, and does not. It
//! neither enrols nor revokes devices: that is done in Tailscale itself.

use crate::http::{base, expect, json_capped, secret, text};
use async_trait::async_trait;
use paapeos_core::model::time;
use paapeos_core::network::access::{
    valid_peer, AccessKey, Endpoint, KeyExpiry, KeyKind, PeerRoute,
};
use paapeos_core::network::{AccessKind, AccessPath, Enrolment, Peer};
use paapeos_core::ports::{ProviderError, ProviderResult};
use reqwest::{Client, RequestBuilder};
use serde_json::Value;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

const PROVIDER: &str = "tailscale";
/// Where the Tailscale API answers.
pub const DEFAULT_URL: &str = "https://api.tailscale.com/api/v2";
/// The coordination server Tailscale clients dial, as they ship.
pub const CONTROL_URL: &str = "https://controlplane.tailscale.com";
/// The largest list of devices read: with every field, a device takes a
/// few kilobytes, so this holds thousands.
pub const DEVICES_MAX: usize = 8 * 1024 * 1024;
/// The largest list of keys read.
pub const KEYS_MAX: usize = 1024 * 1024;
/// The largest single key, or token answer, read.
pub const ONE_MAX: usize = 64 * 1024;
/// The most keys read again one by one.
const KEY_DETAILS_MAX: usize = 50;
/// A token made from an OAuth client is made again this long before it
/// ends.
const TOKEN_MARGIN: Duration = Duration::from_secs(300);

/// How paapeOS signs in to the API.
#[derive(Debug, Clone)]
pub struct Credential {
    /// The file that holds an API access token, or an OAuth client's
    /// secret when `oauth_client_id` is set.
    pub token_file: PathBuf,
    /// The id of an OAuth client, to make short-lived tokens with.
    pub oauth_client_id: Option<String>,
}

/// A tailnet, read through the Tailscale API.
pub struct Tailscale {
    client: Client,
    url: String,
    tailnet: String,
    credential: Credential,
    /// The token made from the OAuth client, and when to make another.
    token: Mutex<Option<(String, Instant)>>,
}

impl Tailscale {
    /// The tailnet `tailnet` (`-`, the credential's own, when `None`) of
    /// the API at `url` ([`DEFAULT_URL`] when `None`).
    pub fn new(
        client: Client,
        url: Option<&str>,
        tailnet: Option<String>,
        credential: Credential,
    ) -> Tailscale {
        Tailscale {
            client,
            url: base(url.unwrap_or(DEFAULT_URL)),
            tailnet: tailnet.unwrap_or_else(|| "-".to_string()),
            credential,
            token: Mutex::new(None),
        }
    }

    /// The bearer token: the API token itself, or one made from the OAuth
    /// client and kept while it lasts.
    async fn bearer(&self) -> ProviderResult<String> {
        let what = if self.credential.oauth_client_id.is_some() {
            "Tailscale OAuth client secret"
        } else {
            "Tailscale API token"
        };
        let stored = secret(&self.credential.token_file, what).await?;
        let Some(client_id) = &self.credential.oauth_client_id else {
            return Ok(stored);
        };
        let mut kept = self.token.lock().await;
        if let Some((token, until)) = kept.as_ref() {
            if Instant::now() < *until {
                return Ok(token.clone());
            }
        }
        let body = json_capped(
            self.client
                .post(format!("{}/oauth/token", self.url))
                .form(&[
                    ("client_id", client_id.as_str()),
                    ("client_secret", &stored),
                ]),
            PROVIDER,
            ONE_MAX,
        )
        .await?;
        let (token, lasts) = parse_token(&body)?;
        let until = Instant::now() + Duration::from_secs(lasts).saturating_sub(TOKEN_MARGIN);
        *kept = Some((token.clone(), until));
        Ok(token)
    }

    async fn get(&self, path: &str, query: &[(&str, &str)], max: usize) -> ProviderResult<Value> {
        let token = self.bearer().await?;
        let request: RequestBuilder = self
            .client
            .get(format!(
                "{}/tailnet/{}{path}",
                self.url,
                encode(&self.tailnet)
            ))
            .query(query)
            .bearer_auth(token);
        let answer = json_capped(request, PROVIDER, max).await;
        if matches!(answer, Err(ProviderError::Unauthorized(_))) {
            // A token made from the OAuth client and refused (the client
            // was revoked, or its scopes changed) is not kept.
            *self.token.lock().await = None;
        }
        answer
    }
}

/// `text` as one path segment.
fn encode(text: &str) -> String {
    url::form_urlencoded::byte_serialize(text.as_bytes()).collect()
}

/// Reads the answer of `POST /oauth/token`: the token, and for how many
/// seconds it works.
///
/// # Errors
///
/// [`ProviderError::Invalid`] without `access_token`.
pub fn parse_token(body: &Value) -> ProviderResult<(String, u64)> {
    let token = text(body, "/access_token")
        .filter(|token| !token.is_empty())
        .ok_or_else(|| {
            ProviderError::Invalid(format!("{PROVIDER}: unexpected response, no access_token"))
        })?;
    // Tailscale documents one hour; an answer without it is kept no longer.
    let lasts = body
        .get("expires_in")
        .and_then(Value::as_u64)
        .unwrap_or(3600);
    Ok((token, lasts))
}

fn strings(value: &Value, key: &str) -> Option<Vec<String>> {
    value.get(key).and_then(Value::as_array).map(|list| {
        list.iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect()
    })
}

/// Reads `GET /tailnet/{tailnet}/devices?fields=all` at `now` (Unix
/// seconds).
///
/// A device whose key ended, or that an administrator has not approved,
/// cannot come in. A tagged device belongs to its tags, as Tailscale
/// says; another to the user who added it. What a field leaves out stays
/// unknown: a device without `connectedToControl` is neither online nor
/// offline, and one without `advertisedRoutes` offers nothing known.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when `devices` is missing.
///
/// # Examples
///
/// ```
/// use paapeos_providers::network::tailscale::parse_devices;
/// use serde_json::json;
///
/// let body = json!({"devices": [{"nodeId": "nAbC1CNTRL", "hostname": "nas",
///     "addresses": ["100.64.0.9"], "authorized": true, "connectedToControl": true,
///     "keyExpiryDisabled": true, "advertisedRoutes": ["192.0.2.0/24"], "enabledRoutes": []}]});
/// let peers = parse_devices(&body, 0)?;
/// assert_eq!(peers[0].name, "nas");
/// assert!(!peers[0].routes.as_ref().unwrap()[0].approved);
/// # Ok::<(), paapeos_core::ports::ProviderError>(())
/// ```
pub fn parse_devices(body: &Value, now: u64) -> ProviderResult<Vec<Peer>> {
    Ok(expect(body.get("devices"), PROVIDER, "devices")?
        .iter()
        .filter_map(|device| {
            let id = text(device, "/nodeId")
                .filter(|id| !id.is_empty())
                .or_else(|| text(device, "/id"))?;
            let key_expiry =
                if device.get("keyExpiryDisabled").and_then(Value::as_bool) == Some(true) {
                    Some(KeyExpiry::Never)
                } else {
                    // A zero time ("0001-01-01T00:00:00Z") reads as unknown.
                    text(device, "/expires")
                        .and_then(|at| time::unix(&at))
                        .map(|at| KeyExpiry::At { at })
                };
            let authorized = device
                .get("authorized")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let tags = strings(device, "tags").unwrap_or_default();
            let owner = if tags.is_empty() {
                text(device, "/user").filter(|user| !user.is_empty())
            } else {
                Some(tags.join(" "))
            };
            let advertised = strings(device, "advertisedRoutes");
            let enabled = strings(device, "enabledRoutes");
            let routes = match (advertised, enabled) {
                (None, None) => None,
                (advertised, enabled) => {
                    let enabled = enabled.unwrap_or_default();
                    Some(
                        advertised
                            .unwrap_or_default()
                            .into_iter()
                            .map(|prefix| PeerRoute {
                                approved: enabled.contains(&prefix),
                                prefix,
                            })
                            .collect(),
                    )
                }
            };
            Some(Peer {
                name: text(device, "/hostname")
                    .filter(|name| !name.is_empty())
                    .or_else(|| text(device, "/name").filter(|name| !name.is_empty()))
                    .unwrap_or_else(|| id.clone()),
                id,
                owner,
                addresses: strings(device, "addresses").unwrap_or_default(),
                online: device.get("connectedToControl").and_then(Value::as_bool),
                last_seen: text(device, "/lastSeen").and_then(|at| time::unix(&at)),
                enabled: authorized && !key_expiry.is_some_and(|expiry| expiry.ended(now)),
                key_expiry,
                routes,
            })
        })
        .collect())
}

/// Reads one key of `GET /tailnet/{tailnet}/keys` or
/// `GET /tailnet/{tailnet}/keys/{id}`; `None` without an id. The secret
/// (`key`, given only when a key is made) is never read.
#[must_use]
pub fn parse_key(key: &Value) -> Option<AccessKey> {
    let id = text(key, "/id").filter(|id| !id.is_empty())?;
    Some(AccessKey {
        id,
        kind: match text(key, "/keyType").as_deref() {
            Some("auth") => KeyKind::Auth,
            Some("api") => KeyKind::Api,
            Some("client") => KeyKind::Client,
            Some("federated") => KeyKind::Federated,
            _ => KeyKind::Unknown,
        },
        description: text(key, "/description").filter(|text| !text.is_empty()),
        created: text(key, "/created").and_then(|at| time::unix(&at)),
        expires: text(key, "/expires").and_then(|at| time::unix(&at)),
    })
}

/// Whether an entry of the list holds only an id (older answers), so the
/// key must be read again on its own.
fn only_an_id(key: &Value) -> bool {
    key.get("keyType").is_none() && key.get("created").is_none()
}

#[async_trait]
impl AccessPath for Tailscale {
    fn kind(&self) -> AccessKind {
        AccessKind::Mesh
    }

    fn read_only(&self) -> bool {
        true
    }

    async fn peers(&self) -> ProviderResult<Vec<Peer>> {
        parse_devices(
            &self
                .get("/devices", &[("fields", "all")], DEVICES_MAX)
                .await?,
            time::now_unix(),
        )
    }

    async fn endpoint(&self) -> ProviderResult<Option<Endpoint>> {
        // Devices come in through Tailscale's coordination server.
        Ok(crate::network::resolve(CONTROL_URL, 443).await)
    }

    async fn enrol(&self, _device: &str) -> ProviderResult<Enrolment> {
        Err(ProviderError::Unsupported(format!(
            "{PROVIDER}: paapeOS only reads a tailnet; let devices in from Tailscale itself"
        )))
    }

    async fn revoke(&self, _peer: &str) -> ProviderResult<()> {
        Err(ProviderError::Unsupported(format!(
            "{PROVIDER}: paapeOS only reads a tailnet; take devices out from Tailscale itself"
        )))
    }

    async fn keys(&self) -> ProviderResult<Vec<AccessKey>> {
        let body = self.get("/keys", &[], KEYS_MAX).await?;
        let mut keys = Vec::new();
        let mut details = 0;
        for entry in expect(body.get("keys"), PROVIDER, "keys")? {
            let id = text(entry, "/id").unwrap_or_default();
            if only_an_id(entry) && valid_peer(&id) && details < KEY_DETAILS_MAX {
                details += 1;
                let one = self.get(&format!("/keys/{id}"), &[], ONE_MAX).await?;
                keys.extend(parse_key(&one));
            } else {
                keys.extend(parse_key(entry));
            }
        }
        Ok(keys)
    }
}
