//! The network services' routes (ADR 28). Each asks a use case and turns
//! its answer into a response; the use case checks the role, the
//! confirmation and the settings, and audits.

use crate::auth::Caller;
use crate::controllers::actions::status_of;
use crate::controllers::pool::person;
use crate::Shared;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use paapeos_app::network::QueryLogError;
use paapeos_app::ActionError;
use paapeos_core::network::ActionRequest;
use serde::Deserialize;
use serde_json::json;

fn error(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "error": message }))).into_response()
}

/// `GET /api/v1/network/filters/{id}`.
pub(crate) async fn filter(State(state): State<Shared>, Path(id): Path<String>) -> Response {
    match state.service.network_filter(&id).await {
        Some(detail) => Json(detail).into_response(),
        None => error(StatusCode::NOT_FOUND, "no DNS filter has that id"),
    }
}

/// `GET /api/v1/network/firewalls/{id}`.
pub(crate) async fn firewall(State(state): State<Shared>, Path(id): Path<String>) -> Response {
    match state.service.network_firewall(&id).await {
        Some(view) => Json(view).into_response(),
        None => error(StatusCode::NOT_FOUND, "no firewall has that id"),
    }
}

/// `GET /api/v1/network/access/{id}`.
pub(crate) async fn access(State(state): State<Shared>, Path(id): Path<String>) -> Response {
    match state.service.network_access(&id).await {
        Some(view) => Json(view).into_response(),
        None => error(StatusCode::NOT_FOUND, "no way into the lab has that id"),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct QueryParams {
    #[serde(default)]
    limit: Option<usize>,
}

/// `GET /api/v1/network/filters/{id}/queries`: what each device asked for.
/// Operators only, off unless `[network] query_log` is on.
pub(crate) async fn queries(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(id): Path<String>,
    params: Result<Query<QueryParams>, axum::extract::rejection::QueryRejection>,
) -> Response {
    let principal = match person(&caller, &headers) {
        Ok(principal) => principal,
        Err(response) => return response,
    };
    let Ok(Query(params)) = params else {
        return error(StatusCode::BAD_REQUEST, "the only parameter is limit");
    };
    match state
        .service
        .filter_queries(&principal, &id, params.limit.unwrap_or(50))
        .await
    {
        Ok(queries) => Json(json!({ "queries": queries })).into_response(),
        Err(problem) => {
            let status = match problem {
                QueryLogError::Off | QueryLogError::NotFound => StatusCode::NOT_FOUND,
                QueryLogError::Forbidden => StatusCode::FORBIDDEN,
                QueryLogError::NotAudited(_) => StatusCode::SERVICE_UNAVAILABLE,
                QueryLogError::Failed(_) => StatusCode::BAD_GATEWAY,
            };
            error(status, &problem.to_string())
        }
    }
}

/// The response to an action that could not be carried out at all.
pub(crate) fn action_error(problem: &ActionError) -> Response {
    match problem {
        ActionError::TooMany { retry_after } => {
            let mut response = error(StatusCode::TOO_MANY_REQUESTS, &problem.to_string());
            response.headers_mut().insert(
                axum::http::header::RETRY_AFTER,
                HeaderValue::from(retry_after.as_secs().max(1)),
            );
            response
        }
        _ => error(StatusCode::SERVICE_UNAVAILABLE, &problem.to_string()),
    }
}

/// `POST /api/v1/network/actions`: `{"action": {...}, "confirm": true}`.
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
    let request: ActionRequest = match serde_json::from_slice(&body) {
        Ok(request) => request,
        Err(problem) => {
            return error(
                StatusCode::BAD_REQUEST,
                &format!("expected {{\"action\": {{\"action\", ...}}, \"confirm\"}}: {problem}"),
            )
        }
    };
    match state.service.network_act(&principal, request).await {
        Ok(answer) => (status_of(&answer.event.outcome), Json(answer)).into_response(),
        Err(problem) => action_error(&problem),
    }
}
