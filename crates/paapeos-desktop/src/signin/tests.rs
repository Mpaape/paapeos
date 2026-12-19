use super::*;
use paapeos_core::session::DeviceRefusalBody;
use std::sync::{Arc, Mutex};

fn pending(interval: u64, expires_in: u64) -> Pending {
    Pending {
        user_code: "BCDF-GHJK".into(),
        verification_uri: "https://paapeos.homelab.example/device".into(),
        verification_uri_complete: "https://paapeos.homelab.example/device?code=BCDF-GHJK".into(),
        qr_svg: None,
        expires_in,
        interval,
        device_code: "secret".into(),
    }
}

fn refused(error: DeviceRefusal) -> Result<DevicePoll, ClientError> {
    Ok(DevicePoll::Refused(DeviceRefusalBody {
        error,
        error_description: String::new(),
    }))
}

fn approved(token: &str) -> Result<DevicePoll, ClientError> {
    let credential: paapeos_core::session::DeviceCredential = serde_json::from_value(
        serde_json::json!({ "access_token": token, "token_type": "Bearer", "expires_in": 3600, "session": "s1", "name": "owner/desktop", "role": "viewer" }),
    )
    .unwrap();
    Ok(DevicePoll::Approved(credential))
}

/// Runs the wait over scripted answers; returns its result and the waits.
async fn run(
    answers: Vec<Result<DevicePoll, ClientError>>,
    pending: Pending,
) -> (Result<Credential, SignInError>, Vec<u64>) {
    let answers = Arc::new(Mutex::new(answers.into_iter()));
    let slept = Arc::new(Mutex::new(Vec::new()));
    let result = {
        let slept = slept.clone();
        wait_with(
            &pending,
            move |code| {
                assert_eq!(code, "secret", "the device code, and only it, is sent");
                let next = answers.lock().unwrap().next().expect("one poll too many");
                async move { next }
            },
            move |duration| {
                slept.lock().unwrap().push(duration.as_secs());
                async {}
            },
        )
        .await
    };
    let slept = slept.lock().unwrap().clone();
    (result, slept)
}

#[tokio::test]
async fn it_waits_the_interval_and_collects_the_credential() {
    let (result, slept) = run(
        vec![
            refused(DeviceRefusal::AuthorizationPending),
            refused(DeviceRefusal::AuthorizationPending),
            approved("paapeos_device_a_b"),
        ],
        pending(5, 600),
    )
    .await;
    assert_eq!(result.unwrap().expose(), "paapeos_device_a_b");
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
        pending(5, 600),
    )
    .await;
    assert!(result.is_ok());
    assert_eq!(slept, vec![5, 10, 10, 15]);
}

#[tokio::test]
async fn a_denial_or_an_expiry_ends_the_wait() {
    let (denied, _) = run(vec![refused(DeviceRefusal::AccessDenied)], pending(5, 600)).await;
    assert!(matches!(denied, Err(SignInError::Denied)));
    let (expired, _) = run(vec![refused(DeviceRefusal::ExpiredToken)], pending(5, 600)).await;
    assert!(matches!(expired, Err(SignInError::Expired)));
    let (odd, _) = run(vec![refused(DeviceRefusal::InvalidGrant)], pending(5, 600)).await;
    assert!(matches!(odd, Err(SignInError::Refused(_))));
}

#[tokio::test]
async fn it_stops_asking_once_the_code_has_expired() {
    let answers = (0..10)
        .map(|_| refused(DeviceRefusal::AuthorizationPending))
        .collect();
    let (result, slept) = run(answers, pending(5, 12)).await;
    assert!(matches!(result, Err(SignInError::Expired)));
    assert_eq!(slept, vec![5, 5, 5], "about twelve seconds of waiting");
}

#[tokio::test]
async fn an_unreachable_server_is_asked_again_until_the_code_expires() {
    let (result, slept) = run(
        vec![
            Err(ClientError::Unreachable("down".into())),
            approved("paapeos_device_a_b"),
        ],
        pending(5, 600),
    )
    .await;
    assert_eq!(result.unwrap().expose(), "paapeos_device_a_b");
    assert_eq!(slept, vec![5, 5]);
}

#[test]
fn the_device_is_named_after_the_program_and_its_system() {
    let name = device_name();
    assert!(name.starts_with("paapeOS desktop"), "{name}");
    assert!(name.contains(std::env::consts::OS), "{name}");
    assert!(name.chars().count() <= 40, "{name}");
}

#[test]
fn a_credential_never_shows_in_debug_output() {
    let credential = Credential::new("paapeos_device_abc_secret");
    assert_eq!(credential.expose(), "paapeos_device_abc_secret");
    let shown = format!(
        "{credential:?} {:?}",
        Start::SignedIn {
            credential: credential.clone(),
            name: "owner/desktop".into()
        }
    );
    assert!(!shown.contains("secret"), "{shown}");
    assert!(shown.contains("owner/desktop"), "{shown}");
}
