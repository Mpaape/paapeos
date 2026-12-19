//! Device approval and per-server credential lifecycle for the Android shell.

use paapeos_client::{Client, ClientConfig, ClientError};
use paapeos_desktop::{signin, vault::Vault};

/// An authorization request ready to display in the Android shell.
pub type Approval = signin::Pending;

/// Result of checking a saved device credential.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Session {
    /// Server is in open mode.
    Open,
    /// Previously saved credential is accepted.
    SignedIn {
        /// Device bearer credential.
        credential: String,
        /// Name reported by the server for this identity.
        name: String,
    },
    /// A person must approve a new device credential.
    ApprovalRequired,
}

/// Errors while contacting the configured server.
pub type AuthError = ClientError;

/// Removes the saved credential for the given server.
///
/// # Errors
/// Returns a vault error when the credential or its Android Keystore key
/// cannot be removed.
pub fn logout(server: &str, vault: &impl Vault) -> Result<(), paapeos_desktop::vault::VaultError> {
    let config = ClientConfig::new(server)
        .map_err(|error| paapeos_desktop::vault::VaultError::Failed(error.to_string()))?;
    vault.forget(config.base().as_str())
}

/// Checks the Android vault and server before starting sign-in.
///
/// # Errors
/// Returns a client error if the server address is invalid or its identity
/// endpoint cannot be reached. Vault read failures are treated as no saved
/// credential so the user can sign in again.
pub async fn session(server: &str, vault: &impl Vault) -> Result<Session, AuthError> {
    let config = ClientConfig::new(server)?;
    if let Some(token) = vault.load(config.base().as_str()).ok().flatten() {
        match Client::new(config.clone().with_token(token.clone()))?
            .whoami()
            .await
        {
            Ok(identity) if identity.signed_in => {
                return Ok(Session::SignedIn {
                    credential: token,
                    name: identity.name.unwrap_or_default(),
                });
            }
            Ok(_) | Err(ClientError::Unauthorized(_)) => {
                let _ = vault.forget(config.base().as_str());
            }
            Err(error) => return Err(error),
        }
    }
    match Client::new(config)?.whoami().await {
        Ok(identity) if identity.mode == "open" => Ok(Session::Open),
        Ok(_) | Err(ClientError::Unauthorized(_)) => Ok(Session::ApprovalRequired),
        Err(error) => Err(error),
    }
}

/// Requests the server's one-time approval code for this Android device.
///
/// # Errors
/// Returns a client error when the address is invalid or the server refuses
/// or cannot serve a device approval request.
pub async fn request_approval(server: &str) -> Result<Approval, AuthError> {
    let client = Client::new(ClientConfig::new(server)?)?;
    signin::ask(&client, "paapeOS Android").await
}

/// Resolves the URL of a service declared by this server for isolated display.
///
/// # Errors
/// Returns an error if the caller cannot read the service registry or the
/// service is absent, malformed, or lacks a usable URL.
pub async fn declared_service(
    server: &str,
    credential: Option<&str>,
    service_id: &str,
) -> Result<paapeos_client::Url, AuthError> {
    let mut config = ClientConfig::new(server)?;
    if let Some(credential) = credential {
        config = config.with_token(credential.to_owned());
    }
    let services = Client::new(config)?.services().await?;
    let service = services
        .into_iter()
        .find(|service| service.service.id == service_id)
        .ok_or_else(|| ClientError::Config("service is not declared".into()))?;
    let address = service
        .service
        .url
        .ok_or_else(|| ClientError::Config("declared service has no URL".into()))?;
    let url = paapeos_client::Url::parse(&address)
        .map_err(|_| ClientError::Config("declared service URL is invalid".into()))?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(ClientError::Config("declared service URL is unsafe".into()));
    }
    Ok(url)
}

/// Checks whether an external link is the URL of a declared service.
///
/// # Errors
/// Returns an error if the service registry cannot be read or no declared
/// service exactly matches the link.
pub async fn declared_service_url(
    server: &str,
    credential: Option<&str>,
    requested: &paapeos_client::Url,
) -> Result<paapeos_client::Url, AuthError> {
    let mut config = ClientConfig::new(server)?;
    if let Some(credential) = credential {
        config = config.with_token(credential.to_owned());
    }
    for service in Client::new(config)?.services().await? {
        let Some(address) = service.service.url else {
            continue;
        };
        let Ok(url) = paapeos_client::Url::parse(&address) else {
            continue;
        };
        if url == *requested
            && matches!(url.scheme(), "http" | "https")
            && url.host_str().is_some()
            && url.username().is_empty()
            && url.password().is_none()
        {
            return Ok(url);
        }
    }
    Err(ClientError::Config("link is not a declared service".into()))
}

/// Redeems a single-use invitation and stores the returned device credential.
///
/// # Errors
/// Returns an error when the address or ticket is invalid, the server refuses
/// the invitation, or the Android vault cannot persist the credential.
pub async fn redeem_invitation(
    server: &str,
    ticket: &str,
    vault: &impl Vault,
) -> Result<String, FinishError> {
    let config = ClientConfig::new(server)?;
    let credential = Client::new(config.clone())?.enrol_device(ticket).await?;
    vault.store(config.base().as_str(), &credential.access_token)?;
    Ok(credential.access_token)
}

/// Waits for approval and persists the resulting credential in the Android vault.
///
/// # Errors
/// Returns an error when the address is invalid, approval is denied or expires,
/// the server cannot be reached, or the vault cannot persist the credential.
pub async fn finish_approval(
    server: &str,
    approval: &Approval,
    vault: &impl Vault,
) -> Result<String, FinishError> {
    let config = ClientConfig::new(server)?;
    let client = Client::new(config.clone())?;
    let credential = signin::wait(&client, approval).await?;
    vault.store(config.base().as_str(), credential.expose())?;
    Ok(credential.expose().to_owned())
}

/// Errors from polling or securing the approved credential.
#[derive(Debug, thiserror::Error)]
pub enum FinishError {
    /// The server request failed.
    #[error(transparent)]
    Client(#[from] ClientError),
    /// Approval failed or expired.
    #[error(transparent)]
    Approval(#[from] signin::SignInError),
    /// Android could not persist the credential.
    #[error(transparent)]
    Vault(#[from] paapeos_desktop::vault::VaultError),
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_desktop::vault::MemoryVault;

    #[test]
    fn logout_forgets_only_the_named_server_credential() {
        let vault = MemoryVault::default();
        vault
            .store("https://one.example.org/", "token-one")
            .unwrap();
        vault
            .store("https://two.example.org/", "token-two")
            .unwrap();

        logout("https://one.example.org/", &vault).unwrap();

        assert_eq!(vault.load("https://one.example.org/").unwrap(), None);
        assert_eq!(
            vault.load("https://two.example.org/").unwrap().as_deref(),
            Some("token-two")
        );
    }

    #[test]
    fn logout_rejects_invalid_server_addresses() {
        let vault = MemoryVault::default();
        assert!(logout("javascript:alert(1)", &vault).is_err());
    }

    #[tokio::test]
    async fn declared_service_lookup_matches_the_public_registry_contract() {
        use axum::{routing::get, Json, Router};

        let app = Router::new().route(
            "/api/v1/services",
            get(|| async {
                Json(serde_json::json!([{
                    "id": "demo",
                    "name": "Demo",
                    "adapter": "generic",
                    "capabilities": [],
                    "modules": [],
                    "url": "http://127.0.0.1:8766/",
                    "runs_on": null,
                    "health": "unknown"
                }]))
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server = format!("http://{}/", listener.local_addr().unwrap());
        let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let by_id = declared_service(&server, Some("fake-device-token"), "demo")
            .await
            .unwrap();
        assert_eq!(by_id.as_str(), "http://127.0.0.1:8766/");
        let by_url = declared_service_url(&server, Some("fake-device-token"), &by_id)
            .await
            .unwrap();
        assert_eq!(by_url, by_id);
        let unlisted = paapeos_client::Url::parse("http://127.0.0.1:8767/").unwrap();
        assert!(
            declared_service_url(&server, Some("fake-device-token"), &unlisted)
                .await
                .is_err()
        );
        task.abort();
    }
}
