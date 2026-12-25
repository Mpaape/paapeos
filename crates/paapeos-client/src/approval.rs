//! Waiting for a person to approve this device (RFC 8628): one loop for the
//! command line, the desktop and Android, so that none of them gives up a
//! code that is still good.

use crate::{Client, ClientError, DevicePoll};
use paapeos_core::session::{DeviceAuthorization, DeviceCredential, DeviceRefusal};
use std::future::Future;
use std::time::{Duration, Instant};

/// Seconds a device waits more after each `slow_down` (RFC 8628 §3.5).
const SLOW_DOWN: u64 = 5;

/// Why signing in did not end with a credential.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SignInError {
    /// A person denied the request.
    #[error("the request was denied")]
    Denied,
    /// Whoever approves gave another verification code, which ends the
    /// request.
    #[error("the verification code given does not match")]
    Mismatch,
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

/// Asks `client`'s server for a code, as `device_name`, once it is known
/// that the two fit ([`fits`]): nobody walks to another device to approve a
/// program that the server does not serve.
///
/// # Errors
///
/// [`ClientError::Incompatible`]; any other [`ClientError`] from asking.
pub async fn ask(client: &Client, device_name: &str) -> Result<DeviceAuthorization, ClientError> {
    fits(client).await?;
    client.device_code(device_name).await
}

/// [`ask`] for the person who calls themselves `person`: whoever approves
/// sees the name, and the device is let in for them.
///
/// # Errors
///
/// As [`ask`].
pub async fn ask_as(
    client: &Client,
    device_name: &str,
    person: &str,
) -> Result<DeviceAuthorization, ClientError> {
    fits(client).await?;
    client.device_code_for(device_name, person).await
}

/// Whether this program and `client`'s server fit (ADR 21). A server that
/// does not answer that question is told apart by what is asked next.
///
/// # Errors
///
/// [`ClientError::Incompatible`], and nothing else.
pub async fn fits(client: &Client) -> Result<(), ClientError> {
    match client.compatibility().await {
        Err(error @ ClientError::Incompatible { .. }) => Err(error),
        _ => Ok(()),
    }
}

/// Whether the code that waits outlives `error`. The server gave it a moment
/// ago, so whatever keeps a question from the server now ends by itself, or
/// the code does: a phone that was put away has no network for a while, not
/// even to look the server's name up, and what stands before a server that
/// restarts answers for it.
fn outlives(error: &ClientError) -> bool {
    match error {
        ClientError::Unreachable(_) | ClientError::Timeout(_) | ClientError::Decode { .. } => true,
        error => error
            .failure()
            .and_then(|(_, status)| status)
            .is_some_and(|status| status == 429 || status >= 500),
    }
}

/// Waits for a person to approve the request `device_code` stands for,
/// asking `client`'s server every `interval` seconds for `expires_in`
/// seconds. `sleep` waits, and may end sooner to have the server asked at
/// once: the code lasts as long all the same.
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
    let since = Instant::now();
    wait_with(interval, expires_in, poll, sleep, || since.elapsed()).await
}

/// [`wait`], with the poll and the time `passed` given too, so its rules are
/// tested without a server or a clock.
///
/// # Errors
///
/// As [`wait`].
pub async fn wait_with<P, PF, S, SF>(
    interval: u64,
    expires_in: u64,
    mut poll: P,
    mut sleep: S,
    passed: impl Fn() -> Duration,
) -> Result<DeviceCredential, SignInError>
where
    P: FnMut() -> PF,
    PF: Future<Output = Result<DevicePoll, ClientError>>,
    S: FnMut(Duration) -> SF,
    SF: Future<Output = ()>,
{
    let mut interval = interval.max(1);
    let lasts = Duration::from_secs(expires_in);
    loop {
        if passed() >= lasts {
            return Err(SignInError::Expired);
        }
        sleep(Duration::from_secs(interval)).await;
        match poll().await {
            Ok(DevicePoll::Approved(credential)) => return Ok(credential),
            Ok(DevicePoll::Refused(body)) => match body.error {
                DeviceRefusal::AuthorizationPending => {}
                DeviceRefusal::SlowDown => interval += SLOW_DOWN,
                DeviceRefusal::AccessDenied if body.mismatch => return Err(SignInError::Mismatch),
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
            Err(error) if outlives(&error) => {}
            Err(error) => return Err(SignInError::Client(error)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::session::DeviceRefusalBody;
    use std::sync::Mutex;

    fn refused(error: DeviceRefusal) -> Result<DevicePoll, ClientError> {
        Ok(DevicePoll::Refused(DeviceRefusalBody {
            error,
            error_description: String::new(),
            mismatch: false,
        }))
    }

    fn approved(token: &str) -> Result<DevicePoll, ClientError> {
        let credential: paapeos_core::session::DeviceCredential = serde_json::from_value(
            serde_json::json!({ "access_token": token, "token_type": "Bearer", "expires_in": 3600, "session": "s1", "name": "owner/desktop", "role": "viewer" }),
        )
        .unwrap();
        Ok(DevicePoll::Approved(credential))
    }

    /// Runs the wait over scripted answers, for a code of `interval` and
    /// `expires_in` seconds; returns its result and the waits.
    async fn run(
        answers: Vec<Result<DevicePoll, ClientError>>,
        (interval, expires_in): (u64, u64),
    ) -> (Result<DeviceCredential, SignInError>, Vec<u64>) {
        let answers = Mutex::new(answers.into_iter());
        let slept = Mutex::new(Vec::new());
        let result = wait_with(
            interval,
            expires_in,
            || {
                let next = answers.lock().unwrap().next().expect("one poll too many");
                async move { next }
            },
            |duration| {
                slept.lock().unwrap().push(duration.as_secs());
                async {}
            },
            || Duration::from_secs(slept.lock().unwrap().iter().sum()),
        )
        .await;
        (result, slept.into_inner().unwrap())
    }

    #[tokio::test]
    async fn it_waits_the_interval_and_collects_the_credential() {
        let (result, slept) = run(
            vec![
                refused(DeviceRefusal::AuthorizationPending),
                refused(DeviceRefusal::AuthorizationPending),
                approved("paapeos_device_a_b"),
            ],
            (5, 600),
        )
        .await;
        assert_eq!(result.unwrap().access_token, "paapeos_device_a_b");
        assert_eq!(slept, vec![5, 5, 5]);
    }

    #[tokio::test]
    async fn slow_down_adds_five_seconds_from_then_on() {
        let (result, slept) = run(
            vec![
                refused(DeviceRefusal::SlowDown),
                refused(DeviceRefusal::AuthorizationPending),
                refused(DeviceRefusal::SlowDown),
                approved("paapeos_device_a_b"),
            ],
            (5, 600),
        )
        .await;
        assert!(result.is_ok());
        assert_eq!(slept, vec![5, 10, 10, 15]);
    }

    #[tokio::test]
    async fn a_denial_or_an_expiry_ends_the_wait() {
        let (denied, _) = run(vec![refused(DeviceRefusal::AccessDenied)], (5, 600)).await;
        assert!(matches!(denied, Err(SignInError::Denied)));
        let (expired, _) = run(vec![refused(DeviceRefusal::ExpiredToken)], (5, 600)).await;
        assert!(matches!(expired, Err(SignInError::Expired)));
        // A restarted server knows no code of before: another one is needed.
        let (gone, _) = run(vec![refused(DeviceRefusal::InvalidGrant)], (5, 600)).await;
        assert!(matches!(gone, Err(SignInError::Expired)));
        let (odd, _) = run(vec![refused(DeviceRefusal::InvalidRequest)], (5, 600)).await;
        assert!(matches!(odd, Err(SignInError::Refused(_))));
    }

    #[tokio::test]
    async fn it_stops_asking_once_the_code_has_expired() {
        let answers = (0..10)
            .map(|_| refused(DeviceRefusal::AuthorizationPending))
            .collect();
        let (result, slept) = run(answers, (5, 12)).await;
        assert!(matches!(result, Err(SignInError::Expired)));
        assert_eq!(slept, vec![5, 5, 5], "about twelve seconds of waiting");
    }

    #[tokio::test]
    async fn an_unreachable_server_is_asked_again_until_the_code_expires() {
        let (result, slept) = run(
            vec![
                Err(ClientError::Unreachable("down".into())),
                Err(ClientError::Timeout("/api/v1/device/token".into())),
                // The house's proxy, while the server behind it restarts.
                Err(ClientError::from_status(502, "api/v1/device/token", "")),
                Err(ClientError::from_status(503, "api/v1/device/token", "")),
                approved("paapeos_device_a_b"),
            ],
            (5, 600),
        )
        .await;
        assert_eq!(result.unwrap().access_token, "paapeos_device_a_b");
        assert_eq!(slept, vec![5; 5]);
    }

    /// Android takes the network from an application that was left, and then
    /// looking the server's name up is what fails first. The code was approved
    /// meanwhile: asking for another one would lose that.
    #[tokio::test]
    async fn a_code_outlives_a_network_that_is_away() {
        let connection = |why: &str| ClientError::Unreachable(format!("connection failed: {why}"));
        let path = "api/v1/device/token";
        for error in [
            connection("failed to lookup address information: No address associated with hostname"),
            connection("Software caused connection abort (os error 103)"),
            // A network that wants its own page seen first answers for it.
            connection("invalid peer certificate: UnknownIssuer"),
            // An answer cut in the middle.
            ClientError::Decode {
                path: path.into(),
                message: "the answer could not be read".into(),
            },
            ClientError::from_status(500, path, ""),
            ClientError::from_status(504, path, ""),
            ClientError::from_status(530, path, ""),
            ClientError::from_status(429, path, ""),
        ] {
            let said = error.to_string();
            let answers = vec![Err(error), approved("paapeos_device_a_b")];
            let (result, _) = run(answers, (5, 600)).await;
            assert!(result.is_ok(), "{said}: {result:?}");
        }
        // What the server says of whoever asks does not pass by itself.
        for status in [401, 403, 404] {
            let error = ClientError::from_status(status, path, "");
            let (result, _) = run(vec![Err(error)], (5, 600)).await;
            assert!(matches!(result, Err(SignInError::Client(_))), "{status}");
        }
    }

    /// Whoever comes back to the application has it ask at once. However often
    /// they do, the code lasts as long as the server said.
    #[tokio::test]
    async fn a_wait_cut_short_does_not_shorten_the_life_of_the_code() {
        let asked = Mutex::new(0);
        let poll = || {
            let mut asked = asked.lock().unwrap();
            *asked += 1;
            let answer = match *asked {
                ..100 => refused(DeviceRefusal::AuthorizationPending),
                _ => approved("paapeos_device_a_b"),
            };
            async move { answer }
        };
        let result = wait_with(5, 60, poll, |_| async {}, || Duration::from_secs(1)).await;
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(*asked.lock().unwrap(), 100);
    }

    #[tokio::test]
    async fn a_wrong_verification_code_is_told_from_a_refusal() {
        for (mismatch, said) in [
            (true, "the verification code given does not match"),
            (false, "the request was denied"),
        ] {
            let body = DeviceRefusalBody {
                error: DeviceRefusal::AccessDenied,
                error_description: String::new(),
                mismatch,
            };
            let poll = || {
                let body = body.clone();
                async move { Ok(DevicePoll::Refused(body)) }
            };
            let ended = wait_with(1, 60, poll, |_| async {}, Duration::default)
                .await
                .unwrap_err();
            assert_eq!(ended.to_string(), said);
        }
    }
}
