//! A mesh way into the lab served by Headscale, the open coordination
//! server for Tailscale clients, through its REST API.
//!
//! Written from the API's OpenAPI description,
//! `gen/openapiv2/headscale/v1/headscale.swagger.json` at the v0.29.8
//! release, and headscale.net/stable/ref/api. That `/api/v1` is frozen from
//! 0.30 and is to be removed in 0.33, which moves to `/api/headscale/v0`;
//! this adapter speaks `/api/v1`.
//!
//! - every call sends `Authorization: Bearer <API key>` (`token_file`,
//!   made with `headscale apikeys create`);
//! - `GET /api/v1/node` lists the devices (`id`, `givenName`, `user.name`,
//!   `ipAddresses`, `online`, `lastSeen`, `expiry`; an unset time is the
//!   year 1);
//! - `GET /api/v1/user?name=` finds the id of the user new devices belong
//!   to (`options.user`), and `POST /api/v1/preauthkey`
//!   `{user, reusable: false, ephemeral: false, expiration}` makes a
//!   single-use key that works for one hour;
//! - `DELETE /api/v1/node/{id}` takes a device out.
//!
//! A device joins with
//! `tailscale up --login-server <public_url> --authkey <key>`. The key is
//! given back once and never kept.

use crate::http::{base, expect, json, secret, text};
use crate::network::{resolve, send};
use async_trait::async_trait;
use paapeos_core::model::time;
use paapeos_core::network::access::{ConfigFormat, Endpoint};
use paapeos_core::network::{AccessKind, AccessPath, Enrolment, Peer};
use paapeos_core::ports::{ProviderError, ProviderResult};
use reqwest::Client;
use serde_json::{json, Value};
use std::path::PathBuf;

const PROVIDER: &str = "headscale";
/// How long a key works.
const KEY_SECONDS: u64 = 3600;

/// A Headscale server.
pub struct Headscale {
    client: Client,
    url: String,
    public_url: String,
    user: Option<String>,
    key_file: PathBuf,
}

impl Headscale {
    /// A server at `url`, reached by devices at `public_url` (`url` when
    /// none), whose new devices belong to `user`.
    pub fn new(
        client: Client,
        url: &str,
        public_url: Option<&str>,
        user: Option<String>,
        key_file: PathBuf,
    ) -> Headscale {
        Headscale {
            client,
            url: base(url),
            public_url: base(public_url.unwrap_or(url)),
            user,
            key_file,
        }
    }

    async fn get(&self, path: &str, query: &[(&str, &str)]) -> ProviderResult<Value> {
        let key = secret(&self.key_file, "Headscale API key").await?;
        json(
            self.client
                .get(format!("{}{path}", self.url))
                .query(query)
                .bearer_auth(key),
            PROVIDER,
        )
        .await
    }
}

/// Reads `GET /api/v1/node`.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when `nodes` is missing.
pub fn parse_nodes(body: &Value, now: u64) -> ProviderResult<Vec<Peer>> {
    Ok(expect(body.get("nodes"), PROVIDER, "nodes")?
        .iter()
        .filter_map(|node| {
            let id = text(node, "/id")?;
            let expired = text(node, "/expiry")
                .and_then(|at| time::unix(&at))
                .is_some_and(|at| at <= now);
            Some(Peer {
                name: text(node, "/givenName")
                    .filter(|name| !name.is_empty())
                    .or_else(|| text(node, "/name"))
                    .unwrap_or_else(|| id.clone()),
                id,
                owner: text(node, "/user/name").filter(|name| !name.is_empty()),
                addresses: node
                    .get("ipAddresses")
                    .and_then(Value::as_array)
                    .map(|list| {
                        list.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default(),
                online: node.get("online").and_then(Value::as_bool),
                last_seen: text(node, "/lastSeen").and_then(|at| time::unix(&at)),
                enabled: !expired,
                key_expiry: None,
                routes: None,
            })
        })
        .collect())
}

/// The id of the first user of `GET /api/v1/user?name=`.
///
/// # Errors
///
/// [`ProviderError::NotFound`] when there is no such user.
pub fn parse_user_id(body: &Value, name: &str) -> ProviderResult<String> {
    expect(body.get("users"), PROVIDER, "users")?
        .iter()
        .find(|user| text(user, "/name").as_deref() == Some(name))
        .and_then(|user| text(user, "/id"))
        .ok_or_else(|| ProviderError::NotFound(format!("{PROVIDER}: no user called {name}")))
}

#[async_trait]
impl AccessPath for Headscale {
    fn kind(&self) -> AccessKind {
        AccessKind::Mesh
    }

    async fn peers(&self) -> ProviderResult<Vec<Peer>> {
        parse_nodes(&self.get("/api/v1/node", &[]).await?, time::now_unix())
    }

    async fn endpoint(&self) -> ProviderResult<Option<Endpoint>> {
        Ok(resolve(&self.public_url, 443).await)
    }

    async fn enrol(&self, device: &str) -> ProviderResult<Enrolment> {
        let Some(user) = &self.user else {
            return Err(ProviderError::Invalid(format!(
                "{PROVIDER}: options.user must name the user new devices belong to"
            )));
        };
        let id = parse_user_id(&self.get("/api/v1/user", &[("name", user)]).await?, user)?;
        let expires = time::now_unix() + KEY_SECONDS;
        let key = secret(&self.key_file, "Headscale API key").await?;
        let body = json(
            self.client
                .post(format!("{}/api/v1/preauthkey", self.url))
                .bearer_auth(key)
                .json(&json!({
                    "user": id,
                    "reusable": false,
                    "ephemeral": false,
                    "expiration": time::rfc3339(expires),
                })),
            PROVIDER,
        )
        .await?;
        let auth_key = text(&body, "/preAuthKey/key").ok_or_else(|| {
            ProviderError::Invalid(format!("{PROVIDER}: unexpected response, no key"))
        })?;
        Ok(Enrolment {
            device: device.to_string(),
            peer: None,
            format: ConfigFormat::Command,
            config: format!(
                "tailscale up --login-server {} --authkey {auth_key} --hostname {device}",
                self.public_url
            ),
            expires: Some(expires),
        })
    }

    async fn revoke(&self, peer: &str) -> ProviderResult<()> {
        let key = secret(&self.key_file, "Headscale API key").await?;
        send(
            self.client
                .delete(format!("{}/api/v1/node/{peer}", self.url))
                .bearer_auth(key),
            PROVIDER,
        )
        .await
    }
}
