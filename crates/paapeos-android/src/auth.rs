//! Passwords, device approval and the per-server credential lifecycle for the
//! Android shell.

use crate::authorities;
use crate::entry::Entry;
use crate::links::Listing;
use crate::update::{self, Newer};
use paapeos_client::{Client, ClientError, Url};
use paapeos_core::gaming::ComputersView;
use paapeos_core::model::time::now_unix;
use paapeos_core::session::{ApplicationSignIn, PasswordSignIn, PHONE_CLIENT};
use paapeos_core::Section;
use paapeos_desktop::links::DeclaredApp;
use paapeos_desktop::signin::{
    AsksCode, CodeError, PasswordError, SignInError, SignedOut, Standing, TypedCode, Wake,
};
use paapeos_desktop::{proxy, signin, vault::Vault};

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
    /// The server refused the saved credential, which was forgotten.
    Revoked,
}

/// What the client does next about a server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Next {
    /// No address is known: ask for one.
    Ask,
    /// Open the shell, with the credential if the server wants one.
    Shell(Option<String>),
    /// Ask the person for their name and their password.
    Password,
    /// Ask to be let in and wait for a person to approve it.
    Approve,
    /// Show the address of a server a link brought, which needs no sign-in or
    /// asks for a password: the person goes on to it by their own hand.
    Confirm,
    /// Ask for the address again, saying this device was revoked.
    Revoked,
    /// Ask for the address again, saying what went wrong.
    Failed(AuthError),
}

/// Errors while contacting the configured server.
pub type AuthError = ClientError;

/// Removes the saved credential for the given server.
///
/// # Errors
/// Returns a vault error when the credential or its Android Keystore key
/// cannot be removed.
pub fn logout(server: &str, vault: &impl Vault) -> Result<(), paapeos_desktop::vault::VaultError> {
    let config = authorities::config(server)
        .map_err(|error| paapeos_desktop::vault::VaultError::Failed(error.to_string()))?;
    vault.forget(config.base().as_str())
}

/// Signs this device out of `server`: ends its session there when the server
/// can be told, and forgets the credential here in any case.
///
/// # Errors
/// Returns a vault error when the credential could not be forgotten.
pub async fn sign_out(
    server: &str,
    credential: Option<&str>,
    vault: &impl Vault,
) -> Result<SignedOut, paapeos_desktop::vault::VaultError> {
    let told = match (credential, authorities::config(server)) {
        (None, _) => SignedOut::Ended,
        (Some(credential), Ok(config)) => {
            signin::end_session(config.with_token(credential.to_owned())).await
        }
        (Some(_), Err(error)) => SignedOut::Untold(error.to_string()),
    };
    logout(server, vault)?;
    Ok(told)
}

/// Checks the Android vault and server before starting sign-in.
///
/// # Errors
/// Returns a client error if the server address is invalid or its identity
/// endpoint cannot be reached. Vault read failures are treated as no saved
/// credential so the user can sign in again.
pub async fn session(server: &str, vault: &impl Vault) -> Result<Session, AuthError> {
    let config = authorities::config(server)?;
    let mut refused = false;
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
                refused = true;
            }
            Err(error) => return Err(error),
        }
    }
    match Client::new(config)?.whoami().await {
        Ok(identity) if identity.mode == "open" => Ok(Session::Open),
        Ok(_) | Err(ClientError::Unauthorized(_)) if refused => Ok(Session::Revoked),
        Ok(_) | Err(ClientError::Unauthorized(_)) => Ok(Session::ApprovalRequired),
        Err(error) => Err(error),
    }
}

/// Where the address of a server came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Given {
    /// It was remembered: the client opens.
    Remembered,
    /// The person just gave it, who is then signing in and is not told of an
    /// earlier revocation.
    Asked,
    /// A link of some page brought it: a stranger may have made it.
    Linked,
}

impl Given {
    /// Where the address of `entry` came from when it is tried again: what a
    /// link brought stays a stranger's until the person answers its page.
    #[must_use]
    pub fn again(entry: &Entry) -> Given {
        if entry.linked() {
            Given::Linked
        } else {
            Given::Asked
        }
    }
}

/// Decides what to do about `server`.
pub async fn next(server: Option<&str>, given: Given, vault: &impl Vault) -> Next {
    let Some(server) = server else {
        return Next::Ask;
    };
    match session(server, vault).await {
        Ok(Session::Open) if given == Given::Linked => Next::Confirm,
        Ok(Session::Open) => Next::Shell(None),
        Ok(Session::SignedIn { credential, .. }) => Next::Shell(Some(credential)),
        Ok(Session::Revoked) if given == Given::Remembered => Next::Revoked,
        Ok(Session::Revoked | Session::ApprovalRequired) => match takes_password(server).await {
            // Nobody types a password before they saw whose page asks for it.
            Ok(true) if given == Given::Linked => Next::Confirm,
            Ok(true) => Next::Password,
            Ok(false) => Next::Approve,
            Err(error) => Next::Failed(error),
        },
        Err(error) => Next::Failed(error),
    }
}

/// Whether some user of `server` has a password ([`signin::takes_password`]).
async fn takes_password(server: &str) -> Result<bool, AuthError> {
    signin::takes_password(&Client::new(authorities::config(server)?)?).await
}

/// The newer version of this client that `server` hands out, if it does. One
/// that does not say, or does not answer, hands out none.
pub async fn newer(server: &str) -> Option<Newer> {
    let client = Client::new(authorities::config(server).ok()?).ok()?;
    let said = client.version().await.ok()?;
    update::newer(server, &said, &update::own_version())
}

/// Signs in to `server` with the name and the password in `ask`, and keeps
/// the credential in the vault, as an approval does. Where a code is asked
/// too, the vault keeps what waits for it: the authenticator app may be on
/// this very telephone, and Android ends an application that was left when it
/// needs the memory ([`asks_code`]).
///
/// # Errors
/// Returns an error when the server does not take them or cannot be asked,
/// or the vault cannot persist the credential.
pub async fn with_password(
    server: &str,
    ask: PasswordSignIn,
    vault: &impl Vault,
) -> Result<String, FinishError> {
    let config = authorities::config(server)?;
    let answer = signin::with_password(&config, ask).await;
    if let Err(PasswordError::AsksCode(asks)) = &answer {
        // Not keeping it only means typing the password again.
        let _ = vault.store(&code_at(server), &asks.stored());
    }
    keep(server, answer?.expose(), vault)
}

/// Signs in to `server` with the `code` typed for the sign-in `asks`, as
/// [`with_password`] does (ADR 90).
///
/// # Errors
/// As [`with_password`]; what waits is forgotten once it is over.
pub async fn with_code(
    server: &str,
    asks: &AsksCode,
    code: TypedCode,
    vault: &impl Vault,
) -> Result<String, FinishError> {
    let config = authorities::config(server)?;
    let answer = signin::with_code(&config, asks, code).await;
    if matches!(answer, Err(CodeError::Over)) {
        let _ = vault.forget(&code_at(server));
    }
    keep(server, answer?.expose(), vault)
}

/// Keeps the credential of this device for `server`, and nothing that waited
/// there any more.
fn keep(server: &str, credential: &str, vault: &impl Vault) -> Result<String, FinishError> {
    vault.store(authorities::config(server)?.base().as_str(), credential)?;
    give_up(server, vault);
    Ok(credential.to_owned())
}

/// Where the vault keeps the sign-in that waits for a code at `server`.
fn code_at(server: &str) -> String {
    format!("{}/#code", server.trim_end_matches('/'))
}

/// The sign-in at `server` that still waits for a code, if one does.
#[must_use]
pub fn asks_code(server: &str, vault: &impl Vault) -> Option<AsksCode> {
    let kept = vault.load(&code_at(server)).ok()??;
    AsksCode::restore(&kept, now_unix())
}

/// After the server refused a request of a shell opened with `credential`,
/// or with none on a server that let everybody in: asks it how this device
/// stands ([`signin::standing`]), and forgets the credential when the server
/// confirms it no longer accepts it. Only that one: when the person signed in
/// again meanwhile, the newer one stays, and nothing was revoked. A network
/// failure, or any other answer, changes nothing.
pub async fn confirm_revoked(
    server: &str,
    credential: Option<&str>,
    vault: &impl Vault,
) -> Standing {
    let Ok(config) = authorities::config(server) else {
        return Standing::Same;
    };
    let standing = signin::standing(&config, credential)
        .await
        .unwrap_or(Standing::Same);
    if standing == Standing::Revoked {
        let kept = vault.load(config.base().as_str()).ok().flatten();
        if kept.is_some() && kept.as_deref() != credential {
            return Standing::Same;
        }
        // A record that cannot be removed now is refused again, and
        // removed, at the next start.
        let _ = logout(server, vault);
    }
    standing
}

/// Whose name a request is made with, once it is known that the server wants
/// one: `typed` now, else the one `kept` from the last time, else nobody's yet,
/// and the person is asked. The kept one goes only to a server the person
/// gave, never to one a link brought.
#[must_use]
pub fn who(typed: Option<String>, kept: Option<String>, given: Given) -> Option<String> {
    typed.or(kept.filter(|_| given != Given::Linked))
}

/// Requests the server's one-time approval code for this Android device, for
/// the person who calls themselves `person`. The vault keeps the request
/// while it waits: Android ends an application that was left when it needs
/// the memory, and the next start goes on with it ([`waiting`]).
///
/// # Errors
/// Returns a client error when the address is invalid or the server refuses
/// or cannot serve a device approval request.
pub async fn request_approval(
    server: &str,
    person: &str,
    vault: &impl Vault,
) -> Result<Approval, AuthError> {
    let client = Client::new(authorities::config(server)?)?;
    let approval = signin::ask_as(&client, PHONE_CLIENT, person).await?;
    // Not keeping it only means asking again.
    let _ = vault.store(&waiting_at(server), &approval.stored(now_unix()));
    Ok(approval)
}

/// Where the vault keeps the request that waits at `server`, beside this
/// device's credential for it: no address of a server ends so.
fn waiting_at(server: &str) -> String {
    format!("{}/#waiting", server.trim_end_matches('/'))
}

/// The request this device made at `server` that still waits there, if one
/// does.
#[must_use]
pub fn waiting(server: &str, vault: &impl Vault) -> Option<Approval> {
    let kept = vault.load(&waiting_at(server)).ok()??;
    Approval::restore(&kept, now_unix())
}

/// Forgets the request, and the sign-in without its code, that wait at
/// `server`: it has its answer, or the person gave it up.
pub fn give_up(server: &str, vault: &impl Vault) {
    let _ = vault.forget(&code_at(server));
    let _ = vault.forget(&waiting_at(server));
}

/// Reads what this server declares, for the links of the shell. A server
/// that lists no web apps, or not to this device, has none.
///
/// # Errors
/// Returns a client error if the address is invalid or the service registry
/// cannot be read.
pub async fn declared(server: &str, credential: Option<&str>) -> Result<Listing, AuthError> {
    let client = signed(server, credential)?;
    let services = client.services().await?;
    let apps = match client.apps().await {
        Ok(Section::Ready(apps)) => apps,
        _ => Vec::new(),
    };
    Ok(Listing { services, apps })
}

/// Whether `server`, which just accepted this device, leaves its visual
/// shell off: there is nothing to open there yet. `ca` holds the authorities
/// the person added to the phone. A server that answers anything else, or
/// nothing, is opened, and says itself what is wrong.
pub async fn shell_is_off(server: &Url, credential: Option<&str>, ca: Option<Vec<u8>>) -> bool {
    let Ok(proxy) = crate::bridge::upstream(server.clone(), proxy::local_origin(), ca) else {
        return false;
    };
    proxy.set_credential(credential.map(Into::into));
    proxy.shell_is_off().await
}

/// Where the screen of `app` goes on to, when the application sent it to sign
/// in with `asked`: the desktop's rule, with this device's `credential`.
pub async fn enter(
    server: &str,
    credential: &str,
    app: &DeclaredApp,
    asked: &ApplicationSignIn,
) -> Option<Url> {
    let config = authorities::config(server).ok()?;
    signin::enter(config.with_token(credential.to_owned()), app, asked).await
}

/// Reads the gaming computers the server shows this device.
///
/// # Errors
/// Returns a client error when the address is invalid or the server does not
/// answer or refuses.
pub async fn computers(server: &str, credential: Option<&str>) -> Result<ComputersView, AuthError> {
    signed(server, credential)?.gaming_computers().await
}

/// A client of `server` that says who it is, when it was signed in.
fn signed(server: &str, credential: Option<&str>) -> Result<Client, AuthError> {
    let mut config = authorities::config(server)?;
    if let Some(credential) = credential {
        config = config.with_token(credential.to_owned());
    }
    Client::new(config)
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
    let config = authorities::config(server)?;
    let client = Client::new(config.clone())?;
    // Before the invitation is spent: it works once.
    paapeos_client::approval::fits(&client).await?;
    let credential = client.enrol_device(ticket).await?;
    vault.store(config.base().as_str(), &credential.access_token)?;
    Ok(credential.access_token)
}

/// Waits for approval and persists the resulting credential in the Android
/// vault. The server is asked every few seconds, and at once when `wake` says
/// so.
///
/// # Errors
/// Returns an error when the address is invalid, approval is denied or expires,
/// the server cannot be reached, or the vault cannot persist the credential.
pub async fn finish_approval(
    server: &str,
    approval: &Approval,
    vault: &impl Vault,
    wake: &Wake,
) -> Result<String, FinishError> {
    let config = authorities::config(server)?;
    let client = Client::new(config.clone())?;
    match signin::wait(&client, approval, wake).await {
        Ok(credential) => {
            // First of all: the server hands it out once.
            let kept = vault.store(config.base().as_str(), credential.expose());
            give_up(server, vault);
            kept?;
            Ok(credential.expose().to_owned())
        }
        // The server could not be asked: the request may still wait there.
        Err(error @ SignInError::Client(_)) => Err(error.into()),
        Err(error) => {
            give_up(server, vault);
            Err(error.into())
        }
    }
}

/// Errors from obtaining or securing the credential.
#[derive(Debug, thiserror::Error)]
pub enum FinishError {
    /// The server request failed.
    #[error(transparent)]
    Client(#[from] ClientError),
    /// The name and the password brought none.
    #[error(transparent)]
    Password(#[from] signin::PasswordError),
    /// The code after them brought none.
    #[error(transparent)]
    Code(#[from] signin::CodeError),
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

    /// A server that answers `whoami` as one in token mode: signed in for
    /// `good`, refused for anything else.
    async fn token_server() -> (String, tokio::task::JoinHandle<()>) {
        use axum::http::{header::AUTHORIZATION, HeaderMap, StatusCode};
        use axum::{response::IntoResponse, routing::get, Json, Router};

        let app = Router::new().route(
            "/api/v1/whoami",
            get(|headers: HeaderMap| async move {
                let token = headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok());
                if token == Some("Bearer good") {
                    Json(serde_json::json!({
                        "mode": "token",
                        "signed_in": true,
                        "name": "owner/phone",
                        "role": "operator"
                    }))
                    .into_response()
                } else {
                    let body = Json(serde_json::json!({"error": "sign in"}));
                    (StatusCode::UNAUTHORIZED, body).into_response()
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server = format!("http://{}/", listener.local_addr().unwrap());
        let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (server, task)
    }

    /// An address nothing listens on.
    async fn nobody() -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        format!("http://{}/", listener.local_addr().unwrap())
    }

    #[tokio::test]
    async fn the_start_decision_for_each_state_of_the_remembered_server() {
        let (server, task) = token_server().await;
        let away = nobody().await;
        let vault = MemoryVault::default();

        // None remembered: the form.
        assert_eq!(next(None, Given::Remembered, &vault).await, Next::Ask);

        // Reachable, with a credential it accepts: the shell.
        vault.store(&server, "good").unwrap();
        assert_eq!(
            next(Some(&server), Given::Remembered, &vault).await,
            Next::Shell(Some("good".into()))
        );

        // Unreachable: the form, and the credential is kept.
        vault.store(&away, "good").unwrap();
        assert!(matches!(
            next(Some(&away), Given::Remembered, &vault).await,
            Next::Failed(ClientError::Unreachable(_))
        ));
        assert_eq!(vault.load(&away).unwrap().as_deref(), Some("good"));

        // Revoked: said once, and the credential is forgotten.
        vault.store(&server, "revoked").unwrap();
        assert_eq!(
            next(Some(&server), Given::Remembered, &vault).await,
            Next::Revoked
        );
        assert_eq!(vault.load(&server).unwrap(), None);
        assert_eq!(
            next(Some(&server), Given::Remembered, &vault).await,
            Next::Approve
        );

        // A person signing in again is asked for approval at once.
        vault.store(&server, "revoked").unwrap();
        assert_eq!(
            next(Some(&server), Given::Asked, &vault).await,
            Next::Approve
        );
        task.abort();
    }

    /// A link may be a stranger's: it opens nothing by itself, and does not
    /// give the person's name away.
    #[tokio::test]
    async fn a_server_a_link_brought_is_neither_opened_nor_told_who_asks() {
        use axum::{routing::get, Json, Router};

        let app = Router::new().route(
            "/api/v1/whoami",
            get(|| async { Json(serde_json::json!({ "mode": "open", "signed_in": false })) }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let open = format!("http://{}/", listener.local_addr().unwrap());
        let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let vault = MemoryVault::default();
        assert_eq!(
            next(Some(&open), Given::Asked, &vault).await,
            Next::Shell(None)
        );
        assert_eq!(
            next(Some(&open), Given::Linked, &vault).await,
            Next::Confirm
        );
        task.abort();

        let (asks, task) = token_server().await;
        assert_eq!(
            next(Some(&asks), Given::Linked, &vault).await,
            Next::Approve
        );
        task.abort();
        let bo = || Some("Bo".to_owned());
        for given in [Given::Remembered, Given::Asked] {
            assert_eq!(who(None, bo(), given), bo());
        }
        assert_eq!(who(None, bo(), Given::Linked), None);
        // Trying it again after a failure is no answer about whose it is.
        let link = crate::entry::parse("paapeos://example.org/").unwrap();
        assert_eq!(who(None, bo(), Given::again(&link)), None);
        assert_eq!(who(None, bo(), Given::again(&link.confirmed())), bo());
        let typed = crate::entry::parse("example.org").unwrap();
        assert_eq!(Given::again(&typed), Given::Asked);
        assert_eq!(who(bo(), None, Given::Linked), bo());
        assert_eq!(who(None, None, Given::Asked), None);
    }

    /// What asks is known on the other side, and for whom.
    #[tokio::test]
    async fn a_request_says_the_name_of_the_person_and_of_this_client() {
        use axum::{extract::RawForm, routing::post, Json, Router};
        use std::sync::{Arc, Mutex};

        let asked = Arc::new(Mutex::new(String::new()));
        let seen = asked.clone();
        let app = Router::new().route(
            "/api/v1/device/code",
            post(move |RawForm(form): RawForm| async move {
                *seen.lock().unwrap() = String::from_utf8(form.to_vec()).unwrap();
                Json(serde_json::json!({
                    "device_code": "secret", "user_code": "BCDF-GHJK",
                    "verification_code": "482913",
                    "verification_uri": "https://paapeos.example.org/device",
                    "verification_uri_complete":
                        "https://paapeos.example.org/device?code=BCDF-GHJK",
                    "expires_in": 300, "interval": 5
                }))
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server = format!("http://{}/", listener.local_addr().unwrap());
        let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let vault = MemoryVault::default();
        let approval = request_approval(&server, "Zé Bo", &vault).await.unwrap();
        assert_eq!(approval.verification.as_deref(), Some("482 913"));
        // Kept while it waits, with all the time it has, and forgotten when
        // the person gives it up.
        let kept = waiting(&server, &vault).unwrap();
        assert_eq!(kept.user_code, approval.user_code);
        assert_eq!(kept.verification, approval.verification);
        assert!((295..=300).contains(&kept.expires_in), "{kept:?}");
        assert_eq!(vault.load(&server).unwrap(), None, "no credential yet");
        give_up(&server, &vault);
        assert_eq!(waiting(&server, &vault), None);
        let form = asked.lock().unwrap().clone();
        assert!(form.contains("name=Z%C3%A9+Bo"), "{form}");
        assert!(form.contains("device_name=paapeOS+Android"), "{form}");
        task.abort();
    }

    #[tokio::test]
    async fn signing_out_ends_this_devices_session_and_forgets_it() {
        use axum::extract::Path;
        use axum::http::HeaderMap;
        use axum::routing::{delete, get};
        use axum::{Json, Router};
        use paapeos_core::model::{AuditEvent, AuditOutcome, Role};
        use paapeos_core::session::{SessionInfo, SessionKind, SessionList};
        use std::sync::{Arc, Mutex};

        let ended = Arc::new(Mutex::new(Vec::new()));
        let seen = ended.clone();
        let session = |id: &str, current: bool| SessionInfo {
            id: id.into(),
            name: "owner/phone".into(),
            role: Role::Operator,
            kind: SessionKind::Device,
            device: String::new(),
            approved_from: None,
            reads: Vec::new(),
            remember: true,
            created_at: "2026-12-01T00:00:00Z".into(),
            last_used_at: "2026-12-01T00:00:00Z".into(),
            expires_at: "2027-12-01T00:00:00Z".into(),
            signed_out: false,
            never_approves: false,
            current,
        };
        let list = SessionList {
            persistent: true,
            sessions: Section::Ready(vec![session("other", false), session("own", true)]),
        };
        let event = AuditEvent {
            id: String::new(),
            at: "2026-12-01T00:00:00Z".into(),
            actor: "owner/phone".into(),
            action: "session.revoke".into(),
            target: "owner/phone".into(),
            outcome: AuditOutcome::Succeeded,
            operation: None,
            via: None,
            reason: None,
        };
        let app = Router::new()
            .route("/api/v1/sessions", get(move || async move { Json(list) }))
            .route(
                "/api/v1/sessions/{id}",
                delete(
                    move |Path(id): Path<String>, headers: HeaderMap| async move {
                        let said = headers["authorization"].to_str().unwrap().to_owned();
                        seen.lock().unwrap().push((id, said));
                        Json(event)
                    },
                ),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server = format!("http://{}/", listener.local_addr().unwrap());
        let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let vault = MemoryVault::default();
        vault.store(&server, "good").unwrap();
        let told = sign_out(&server, Some("good"), &vault).await.unwrap();
        assert_eq!(told, SignedOut::Ended);
        assert_eq!(
            *ended.lock().unwrap(),
            [("own".to_owned(), "Bearer good".to_owned())]
        );
        assert_eq!(vault.load(&server).unwrap(), None);
        task.abort();

        // A server that cannot be told: forgotten here, and said so.
        let away = nobody().await;
        vault.store(&away, "good").unwrap();
        let told = sign_out(&away, Some("good"), &vault).await.unwrap();
        assert!(matches!(told, SignedOut::Untold(_)), "{told:?}");
        assert_eq!(vault.load(&away).unwrap(), None);
    }

    #[tokio::test]
    async fn only_a_server_without_the_shell_is_said_to_have_it_off() {
        use axum::http::{HeaderMap, StatusCode};
        use axum::{routing::get, Router};

        // As the server does: nobody's page without a sign-in.
        let shell = |status: StatusCode| {
            get(move |headers: HeaderMap| async move {
                if headers.contains_key("authorization") {
                    status
                } else {
                    StatusCode::UNAUTHORIZED
                }
            })
        };
        let app = Router::new()
            .route("/on/shell", shell(StatusCode::OK))
            .route("/broken/shell", shell(StatusCode::INTERNAL_SERVER_ERROR));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let at = |path: &str| Url::parse(&format!("{base}/{path}/")).unwrap();
        assert!(shell_is_off(&at("off"), Some("good"), None).await);
        assert!(!shell_is_off(&at("on"), Some("good"), None).await);
        assert!(!shell_is_off(&at("on"), None, None).await);
        assert!(!shell_is_off(&at("broken"), Some("good"), None).await);
        let away = Url::parse(&nobody().await).unwrap();
        assert!(!shell_is_off(&away, Some("good"), None).await);
        task.abort();
    }

    #[tokio::test]
    async fn only_a_confirmed_refusal_forgets_the_credential() {
        let (server, task) = token_server().await;
        let away = nobody().await;
        let vault = MemoryVault::default();
        vault.store(&server, "good").unwrap();
        vault.store(&away, "good").unwrap();

        for address in [&server, &away] {
            let standing = confirm_revoked(address, Some("good"), &vault).await;
            assert_eq!(standing, Standing::Same);
        }
        assert_eq!(vault.load(&server).unwrap().as_deref(), Some("good"));
        assert_eq!(vault.load(&away).unwrap().as_deref(), Some("good"));

        vault.store(&server, "revoked").unwrap();
        let standing = confirm_revoked(&server, Some("revoked"), &vault).await;
        assert_eq!(standing, Standing::Revoked);
        assert_eq!(vault.load(&server).unwrap(), None);
        assert_eq!(vault.load(&away).unwrap().as_deref(), Some("good"));
        task.abort();
    }

    #[tokio::test]
    async fn a_sign_in_made_while_the_server_is_asked_is_kept() {
        use axum::{http::StatusCode, routing::get, Router};
        use std::sync::{Arc, OnceLock};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server = format!("http://{}/", listener.local_addr().unwrap());
        let vault = Arc::new(MemoryVault::default());
        vault.store(&server, "old").unwrap();
        // The person signs in again while the server is being asked.
        let again = OnceLock::from((vault.clone(), server.clone()));
        let app = Router::new().route(
            "/api/v1/whoami",
            get(move || async move {
                let (vault, server) = again.get().unwrap();
                vault.store(server, "new").unwrap();
                StatusCode::UNAUTHORIZED
            }),
        );
        let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let standing = confirm_revoked(&server, Some("old"), &*vault).await;
        assert_eq!(standing, Standing::Same);
        assert_eq!(vault.load(&server).unwrap().as_deref(), Some("new"));
        task.abort();
    }

    #[tokio::test]
    async fn an_open_server_is_left_only_when_it_begins_to_ask_for_a_sign_in() {
        use axum::{routing::get, Json, Router};

        let app = Router::new().route(
            "/api/v1/whoami",
            get(|| async {
                Json(serde_json::json!({
                    "mode": "open",
                    "signed_in": false,
                    "role": "viewer"
                }))
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let open = format!("http://{}/", listener.local_addr().unwrap());
        let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let (asks, asking) = token_server().await;
        let vault = MemoryVault::default();
        for (server, standing) in [
            // It refuses actions too, and that says nothing.
            (&open, Standing::Same),
            (&asks, Standing::AsksNow),
            (&nobody().await, Standing::Same),
        ] {
            assert_eq!(confirm_revoked(server, None, &vault).await, standing);
        }
        task.abort();
        asking.abort();
    }

    #[tokio::test]
    async fn what_the_server_declares_is_read_from_its_registry() {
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

        // No web apps are listed: the services are still there.
        let listing = declared(&server, Some("fake-device-token")).await.unwrap();
        assert_eq!(listing.services.len(), 1);
        assert_eq!(listing.services[0].service.id, "demo");
        assert!(listing.apps.is_empty());
        assert!(declared(&nobody().await, None).await.is_err());
        task.abort();
    }

    #[tokio::test]
    async fn the_gaming_computers_are_read_as_this_device() {
        use axum::http::{HeaderMap, StatusCode};
        use axum::{routing::get, Json, Router};
        use paapeos_core::gaming::{ComputerEntry, ComputerState};

        let app = Router::new().route(
            "/api/v1/games/computers",
            get(|headers: HeaderMap| async move {
                if headers.get("authorization").map(|value| value.as_bytes())
                    != Some(b"Bearer fake-device-token")
                {
                    return Err(StatusCode::UNAUTHORIZED);
                }
                Ok(Json(ComputersView {
                    computers: vec![ComputerEntry {
                        id: "tower".into(),
                        name: "Tower".into(),
                        address: "192.0.2.40:47989".into(),
                        program: "Moonlight".into(),
                        apps: vec!["Desktop".into()],
                        state: Section::Ready(ComputerState::off()),
                        may_wake: false,
                        waking: false,
                        may_release: false,
                        yours: false,
                    }],
                }))
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server = format!("http://{}/", listener.local_addr().unwrap());
        let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let view = computers(&server, Some("fake-device-token")).await.unwrap();
        assert_eq!(view.computers[0].id, "tower");
        assert!(matches!(
            computers(&server, None).await,
            Err(ClientError::Unauthorized(_))
        ));
        task.abort();
    }
}
