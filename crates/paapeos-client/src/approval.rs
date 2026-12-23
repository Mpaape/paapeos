//! Waiting for a person to approve this device (RFC 8628): one loop for the
//! command line, the desktop and Android, so that none of them gives up a
//! code that is still good.

use crate::trouble::Trouble;
use crate::{Client, ClientError, DevicePoll};
use paapeos_core::session::{DeviceCredential, DeviceRefusal};
use std::future::Future;
use std::time::Duration;

/// Seconds a device waits more after each `slow_down` (RFC 8628 §3.5).
const SLOW_DOWN: u64 = 5;

/// Why signing in did not end with a credential.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SignInError {
    /// A person denied the request.
    #[error("the request was denied")]
    Denied,
    /// The code expired before anyone approved it, or the server no longer
    /// knows it: a restart cancels the codes that wait.
    #[error("the code expired before it was approved")]
    Expired,
    /// The server refused it for another reason, in its words.
    #[error("the server refused: {0}")]
    Refused(String),
    /// The server could not be asked.
    #[error(transparent)]
    Client(#[from] ClientError),
}

/// Waits for a person to approve the request `device_code` stands for,
/// asking `client`'s server every `interval` seconds for `expires_in`
/// seconds; `sleep` waits.
///
/// # Errors
///
/// [`SignInError::Denied`], [`SignInError::Expired`], or
/// [`SignInError::Refused`] with the server's reason.
pub async fn wait<S, SF>(
    client: &Client,
    device_code: &str,
    interval: u64,
    expires_in: u64,
    sleep: S,
) -> Result<DeviceCredential, SignInError>
where
    S: FnMut(Duration) -> SF,
    SF: Future<Output = ()>,
{
    let poll = || client.device_token(device_code);
    wait_with(interval, expires_in, poll, sleep).await
}

/// [`wait`], with the poll given too, so its rules are tested without a
/// server or a clock.
///
/// # Errors
///
/// As [`wait`].
pub async fn wait_with<P, PF, S, SF>(
    interval: u64,
    expires_in: u64,
    mut poll: P,
    mut sleep: S,
) -> Result<DeviceCredential, SignInError>
where
    P: FnMut() -> PF,
    PF: Future<Output = Result<DevicePoll, ClientError>>,
    S: FnMut(Duration) -> SF,
    SF: Future<Output = ()>,
{
    let mut interval = interval.max(1);
    let mut waited = 0;
    loop {
        if waited >= expires_in {
            return Err(SignInError::Expired);
        }
        sleep(Duration::from_secs(interval)).await;
        waited += interval;
        match poll().await {
            Ok(DevicePoll::Approved(credential)) => return Ok(credential),
            Ok(DevicePoll::Refused(body)) => match body.error {
                DeviceRefusal::AuthorizationPending => {}
                DeviceRefusal::SlowDown => interval += SLOW_DOWN,
                DeviceRefusal::AccessDenied => return Err(SignInError::Denied),
                DeviceRefusal::ExpiredToken | DeviceRefusal::InvalidGrant => {
                    return Err(SignInError::Expired)
                }
                other => {
                    return Err(SignInError::Refused(if body.error_description.is_empty() {
                        other.slug().to_string()
                    } else {
                        body.error_description
                    }))
                }
            },
            // The server, its proxy or the network is away for a moment: the
            // code is still good until it expires.
            Err(error) if error.trouble().is_some_and(Trouble::passes) => {}
            Err(error) => return Err(SignInError::Client(error)),
        }
    }
}
