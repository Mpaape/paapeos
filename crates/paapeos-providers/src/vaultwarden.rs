//! Whether a Vaultwarden (Bitwarden-compatible) vault is reachable.
//!
//! paapeOS never reads secrets: it only reports that the vault answers.

use crate::http::{base, json, text};
use async_trait::async_trait;
use paapeos_core::model::VaultStatus;
use paapeos_core::ports::{ProviderResult, VaultProvider};
use reqwest::Client;

/// A [`VaultProvider`] that asks a Vaultwarden server for its public
/// `/api/config`, to tell that it answers and which version it runs. It
/// sends no credentials.
pub struct Vaultwarden {
    client: Client,
    url: String,
}

impl Vaultwarden {
    /// A server at `url`.
    pub fn new(client: Client, url: &str) -> Vaultwarden {
        Vaultwarden {
            client,
            url: base(url),
        }
    }
}

#[async_trait]
impl VaultProvider for Vaultwarden {
    async fn status(&self) -> ProviderResult<VaultStatus> {
        let request = self.client.get(format!("{}/api/config", self.url));
        let body = json(request, "vaultwarden").await?;
        Ok(VaultStatus {
            url: self.url.clone(),
            version: text(&body, "/version"),
        })
    }
}
