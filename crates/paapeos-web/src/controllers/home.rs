//! The smart home's routes (ADR 26). The use case decides and audits;
//! these only read the request and turn the answer into a response.

use crate::auth::Caller;
use crate::controllers::pool::person;
use crate::{lang_from, Shared};
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use paapeos_app::screens::home::home as home_screen;
use paapeos_app::ActionError;
use paapeos_core::home::{HomeActionRequest, HomeView};
use paapeos_core::model::AuditOutcome;
use serde_json::json;

fn error(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "error": message }))).into_response()
}

/// `GET /api/v1/home`: the home, with what the caller may do on each device.
pub(crate) async fn home(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
) -> Json<HomeView> {
    Json(state.service.home(caller.principal.as_ref()).await)
}

/// `GET /api/v1/home/ui`: the home as a screen of blocks.
pub(crate) async fn home_ui(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    let lang = lang_from(&headers, state.server.default_lang);
    let texts = state.texts(lang, caller.principal.as_ref());
    let view = state.service.home(caller.principal.as_ref()).await;
    Json(home_screen(&texts, &view)).into_response()
}

/// `POST /api/v1/home/actions`: an action on one device, for a person's
/// token, or a browser session that sends its CSRF token.
pub(crate) async fn act(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let principal = match person(&caller, &headers) {
        Ok(principal) => principal,
        Err(response) => return response,
    };
    let request: HomeActionRequest = match serde_json::from_slice(&body) {
        Ok(request) => request,
        Err(problem) => {
            return error(
                StatusCode::BAD_REQUEST,
                &format!(
                    "expected {{\"device\", \"action\", \"value\"?, \"confirm\"?}}: {problem}"
                ),
            )
        }
    };
    match state.service.home_act(&principal, &request).await {
        Ok(answer) => {
            let status = match &answer.event.outcome {
                AuditOutcome::Succeeded => StatusCode::OK,
                AuditOutcome::Refused(_) if answer.needs_confirmation => StatusCode::CONFLICT,
                AuditOutcome::Refused(_) => StatusCode::FORBIDDEN,
                AuditOutcome::Failed(_) => StatusCode::BAD_GATEWAY,
                _ => StatusCode::ACCEPTED,
            };
            (status, Json(answer)).into_response()
        }
        Err(ActionError::TooMany { retry_after }) => {
            let mut response = error(
                StatusCode::TOO_MANY_REQUESTS,
                &ActionError::TooMany { retry_after }.to_string(),
            );
            response.headers_mut().insert(
                axum::http::header::RETRY_AFTER,
                axum::http::HeaderValue::from(retry_after.as_secs().max(1)),
            );
            response
        }
        Err(problem) => error(StatusCode::SERVICE_UNAVAILABLE, &problem.to_string()),
    }
}
