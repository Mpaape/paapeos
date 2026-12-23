//! The Security module (`/api/v1/security`, `/api/v1/trust`, ADR 33).
//! Answers are the contract types of [`paapeos_core::exposure`]; the two
//! actions go through the catalog ([`Client::call_action`]).

use crate::apps::encode;
use crate::{Client, ClientConfig, ClientError};
use paapeos_core::exposure::reach::ServiceReach;
use paapeos_core::exposure::View;
use serde::{Deserialize, Serialize};

/// The house's authority as `GET /api/v1/trust` gives it: public data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HouseAuthority {
    /// Its subject.
    pub subject: String,
    /// Its SHA-256 fingerprint, `AB:CD:...`.
    pub fingerprint: String,
    /// When it ends, in Unix seconds.
    #[serde(default)]
    pub not_after: Option<u64>,
    /// The certificate in PEM.
    pub pem: String,
}

impl Client {
    /// `GET /api/v1/security`: every service compared, the house's
    /// certificates, what to look at.
    ///
    /// # Errors
    ///
    /// A [`ClientError`] when the server cannot be asked or refuses.
    pub async fn security(&self) -> Result<View, ClientError> {
        self.get("api/v1/security").await
    }

    /// `GET /api/v1/security/services/{id}`: one service, compared.
    ///
    /// # Errors
    ///
    /// [`ClientError::NotFound`] for a service the server does not have.
    pub async fn security_service(&self, id: &str) -> Result<ServiceReach, ClientError> {
        self.get(&format!("api/v1/security/services/{}", encode(id)))
            .await
    }

    /// [`Client::trust`] from a server whose certificate is not checked: the
    /// only thing a device can ask before it knows who signs it. No token
    /// goes with it, whatever `config` holds. **What answers proves nothing
    /// of itself**: show its fingerprint, and trust it only once a person has
    /// compared it with what a device already in the house shows (ADR 33).
    ///
    /// # Errors
    ///
    /// As [`Client::trust`].
    pub async fn unverified_authority(
        config: &ClientConfig,
    ) -> Result<HouseAuthority, ClientError> {
        let config = ClientConfig {
            token: None,
            extra_ca_pem: Vec::new(),
            ..config.clone()
        };
        Client::build(config, false)?.trust().await
    }

    /// `GET /api/v1/trust`: the house's authority. Public: it needs no
    /// sign-in, so whoever answers it is not proven to be the house;
    /// compare its fingerprint with what a signed-in session gives.
    ///
    /// # Errors
    ///
    /// [`ClientError::NotFound`] when the server knows no internal
    /// authority.
    pub async fn trust(&self) -> Result<HouseAuthority, ClientError> {
        self.get("api/v1/trust").await
    }
}
