//! What the server's own command, `paaped approve`, asks the server that
//! runs on the same machine (ADR 86): which devices wait, and to let one in.
//!
//! These routes are not in the catalog, because to everybody else they do
//! not exist: a request is answered here only when it comes from this machine,
//! no proxy forwarded it, and it shows the key the server wrote for the
//! account it runs as. Anything else goes on and gets the `404` of an unknown
//! address. Nothing else identifies a caller here: not a session, not a
//! token, not being the server's own probe.

use crate::auth::DeviceLoginError;
use crate::controllers::device::tell_of_admission;
use crate::controllers::password::{tell_of_password, Changed};
use crate::controllers::second_factor::{tell_of_second_factor, Done};
use crate::Shared;
use axum::extract::{ConnectInfo, Request};
use axum::http::{header, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use paapeos_app::device_login::{DeviceError, Waiting};
use paapeos_app::passwords::PasswordError;
use paapeos_core::model::{time, Role};
use paapeos_core::session::SessionKind;
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;

/// Where these routes are.
pub const PREFIX: &str = "/local/v1/";
/// The scheme of the `Authorization` header that carries the key.
pub const SCHEME: &str = "Local ";
/// The most requests the command is shown at once.
pub const LISTED: usize = 3;
/// The largest body these routes read.
const BODY: usize = 4096;
/// Whose word a password set here is by, in the audit log.
const SERVER: &str = "server";

/// `GET /local/v1/requests`: how the server stands and what waits.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Standing {
    /// The server's version.
    pub version: String,
    /// `[server] public_url`.
    pub address: Option<String>,
    /// Whether no administrator ever signed in: the device let in then
    /// becomes one.
    pub setup: bool,
    /// Whether users can be kept: `[state] path` is set.
    pub keeps_users: bool,
    /// The users, by name.
    pub users: Vec<User>,
    /// How many devices are signed in, and could answer a request.
    #[serde(default)]
    pub connected: usize,
    /// The requests that wait, the newest first, at most [`LISTED`].
    pub requests: Vec<Asks>,
}

/// One user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct User {
    /// The name everything records.
    pub name: String,
    /// The name people read.
    pub shown: String,
    /// What they may do.
    pub role: Role,
}

/// One request that waits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asks {
    /// Its id.
    pub id: String,
    /// What asks, by its rough name; may be empty.
    pub device: String,
    /// Where from; may be empty.
    pub from: String,
    /// Whether that is inside the local networks.
    pub inside: bool,
    /// The name typed there; may be empty.
    pub name: String,
    /// Whether it is a program and not a browser.
    pub program: bool,
    /// How many seconds ago it was made.
    pub seconds: u64,
}

impl Asks {
    fn of(waiting: &Waiting, now: u64) -> Asks {
        Asks {
            id: waiting.id.clone(),
            device: waiting.device.clone(),
            from: waiting.from.clone(),
            inside: waiting.inside,
            name: waiting.name.clone(),
            program: waiting.kind == SessionKind::Device,
            seconds: now.saturating_sub(waiting.requested_at),
        }
    }
}

/// `POST /local/v1/answer`: the verification code typed at the command.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnswerBody {
    /// The code.
    pub code: String,
    /// The requests the command had listed; every one that waits when
    /// absent. A wrong code ends all of them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listed: Option<Vec<String>>,
}

/// `POST /local/v1/approve`: whom the answered request is for.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApproveBody {
    /// The request.
    pub id: String,
    /// The user; without one it becomes the first administrator, whose name
    /// its own page asks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
}

/// `POST /local/v1/password`: the new password of a user (ADR 89).
#[derive(Clone, Serialize, Deserialize)]
pub struct PasswordBody {
    /// The user, by the name everything records.
    pub user: String,
    /// The password.
    pub password: String,
}

/// `POST /local/v1/second-factor`: whose second factor is turned off
/// (ADR 90), for who lost the telephone and the recovery codes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SecondFactorOffBody {
    /// The user, by the name everything records.
    pub user: String,
}

/// The answer to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecondFactorOff {
    /// Whether it was on.
    pub was_on: bool,
}

/// Answers a request of the server's own command ([`is_the_command`]).
pub(crate) async fn answer(state: Shared, request: Request) -> Response {
    let route = request.uri().path().trim_start_matches(PREFIX).to_string();
    let mut response = match (request.method().clone(), route.as_str()) {
        (Method::GET, "requests") => standing(&state).await,
        // For `paaped --check`: whoever has the key reads the state itself
        // when the server is stopped.
        (Method::GET, "settings") => match state.service.settings() {
            Some(settings) => Json(settings.current()).into_response(),
            None => StatusCode::NOT_FOUND.into_response(),
        },
        (Method::POST, "answer") => match body(request).await {
            Some(body) => answered(&state, body).await,
            None => StatusCode::BAD_REQUEST.into_response(),
        },
        (Method::POST, "approve") => match body(request).await {
            Some(body) => approved(&state, body).await,
            None => StatusCode::BAD_REQUEST.into_response(),
        },
        (Method::POST, "password") => match body(request).await {
            Some(body) => password(&state, body).await,
            None => StatusCode::BAD_REQUEST.into_response(),
        },
        (Method::POST, "second-factor") => match body(request).await {
            Some(body) => second_factor_off(&state, body).await,
            None => StatusCode::BAD_REQUEST.into_response(),
        },
        _ => StatusCode::NOT_FOUND.into_response(),
    };
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("no-store"),
    );
    response
}

/// Whether `request` is the command's: for one of its routes, from this
/// machine, forwarded by nobody, with the key.
pub(crate) fn is_the_command(state: &Shared, request: &Request) -> bool {
    if !request.uri().path().starts_with(PREFIX) {
        return false;
    }
    let near = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|info| info.0.ip().to_canonical())
        .is_some_and(|peer| peer.is_loopback() || state.auth.is_own_address(peer));
    let headers = request.headers();
    let forwarded = headers.contains_key("forwarded") || headers.contains_key("x-forwarded-for");
    let key = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix(SCHEME));
    near && !forwarded && key.is_some_and(|key| state.auth.is_local_key(key))
}

async fn body<T: serde::de::DeserializeOwned>(request: Request) -> Option<T> {
    let bytes = axum::body::to_bytes(request.into_body(), BODY).await.ok()?;
    serde_json::from_slice(&bytes).ok()
}

async fn standing(state: &Shared) -> Response {
    let now = time::now_unix();
    let users = state
        .auth
        .roster()
        .people()
        .map(|person| User {
            name: person.name.clone(),
            shown: person.shown().to_string(),
            role: person.role,
        })
        .collect();
    let waiting = state.auth.waiting_locally().await;
    Json(Standing {
        version: state.version.to_string(),
        address: state.server.public_base().ok().flatten(),
        setup: state.auth.in_setup(),
        keeps_users: state.auth.remembers(),
        users,
        connected: state.auth.connected().await,
        requests: waiting
            .iter()
            .take(LISTED)
            .map(|waiting| Asks::of(waiting, now))
            .collect(),
    })
    .into_response()
}

async fn answered(state: &Shared, body: AnswerBody) -> Response {
    let answered = state
        .auth
        .answer_locally(body.listed.as_deref(), &body.code)
        .await;
    match answered {
        Ok(waiting) => Json(Asks::of(&waiting, time::now_unix())).into_response(),
        Err(error) => refused(&error),
    }
}

async fn approved(state: &Shared, body: ApproveBody) -> Response {
    match state
        .auth
        .admit_locally(&body.id, body.user.as_deref())
        .await
    {
        Ok(admitted) => {
            let first = state
                .i18n
                .t(state.server.default_lang, "approve.let_in_first");
            let person = if admitted.person.is_empty() {
                first
            } else {
                &admitted.person
            };
            tell_of_admission(state, person, &admitted.by, &admitted.device, &body.id).await;
            StatusCode::NO_CONTENT.into_response()
        }
        Err(error) => refused(&error),
    }
}

async fn password(state: &Shared, body: PasswordBody) -> Response {
    let first = state.auth.has_password(&body.user) != Some(true);
    let set = state
        .auth
        .set_password(SERVER, &body.user, &body.password, None, None)
        .await;
    match set {
        Ok(true) => {
            tell_of_password(state, &body.user, Changed::ByTheServer { first }).await;
            StatusCode::NO_CONTENT.into_response()
        }
        Ok(false) => StatusCode::GONE.into_response(),
        Err(error) => {
            let status = match error {
                PasswordError::Unavailable(_) => StatusCode::SERVICE_UNAVAILABLE,
                _ => StatusCode::UNPROCESSABLE_ENTITY,
            };
            (status, error.to_string()).into_response()
        }
    }
}

async fn second_factor_off(state: &Shared, body: SecondFactorOffBody) -> Response {
    match state.auth.turn_off_second_factor(SERVER, &body.user).await {
        Ok(Some(was_on)) => {
            if was_on {
                tell_of_second_factor(state, &body.user, Done::ByTheServer).await;
            }
            Json(SecondFactorOff { was_on }).into_response()
        }
        Ok(None) => StatusCode::GONE.into_response(),
        Err(error) => (StatusCode::SERVICE_UNAVAILABLE, error.to_string()).into_response(),
    }
}

fn refused(error: &DeviceLoginError) -> Response {
    let status = match error {
        DeviceLoginError::Refused(DeviceError::NotFound) => StatusCode::GONE,
        DeviceLoginError::Refused(DeviceError::Mismatch) => StatusCode::CONFLICT,
        DeviceLoginError::Refused(DeviceError::NotAllowed(_)) => StatusCode::FORBIDDEN,
        _ => StatusCode::SERVICE_UNAVAILABLE,
    };
    (
        status,
        Json(serde_json::json!({ "error": error.to_string() })),
    )
        .into_response()
}
