//! The machine pool's routes (ADR 10). Each asks a use case of
//! [`Pool`] and turns its answer, or its refusal, into a response: the use
//! cases check the roles, decide and audit.
//!
//! A refusal is `{"error", "kind", "message"}` with a status that matches
//! its kind; the `kind` is what a client acts on. When the pool is off, the
//! two lists answer `{"enabled": false}` and every other route refuses with
//! the kind `disabled`.

use crate::auth::{Caller, Via};
use crate::controllers::actions::CSRF_HEADER;
use crate::{same_origin, Shared};
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use paapeos_app::pool::{Pool, PoolError};
use paapeos_core::api::pool::{
    CreateEnrolment, DrainRequest, HeartbeatRequest, JoinRequest, LabelsRequest, LogsQuery,
    LogsRequest, MachineList, PoolRefusal, PoolRefusalBody, PoolRefusalKind, ReportRequest,
    SessionRequest, StartRequest, TaskList, TasksQuery, WorkRequest,
};
use paapeos_core::model::Principal;
use paapeos_core::pool::{MachineId, TaskId, TaskRequest};
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::json;

/// How many tasks a list holds when the caller does not say.
const TASKS_PAGE: usize = 100;
/// How many chunks of output a read holds when the caller does not say.
const LOGS_PAGE: usize = 500;

type Answer = Result<Response, Response>;

/// The HTTP status of a refusal of `kind`.
pub(crate) fn status_of(kind: PoolRefusalKind) -> StatusCode {
    match kind {
        PoolRefusalKind::Policy | PoolRefusalKind::Enrolment => StatusCode::FORBIDDEN,
        PoolRefusalKind::Disabled | PoolRefusalKind::NotFound => StatusCode::NOT_FOUND,
        PoolRefusalKind::NotCurrent
        | PoolRefusalKind::OldIncarnation
        | PoolRefusalKind::State
        | PoolRefusalKind::Conflict => StatusCode::CONFLICT,
        _ => StatusCode::BAD_REQUEST,
    }
}

fn refusal(kind: PoolRefusalKind, message: &str) -> Response {
    let body = PoolRefusalBody::from(PoolRefusal {
        kind,
        message: message.to_string(),
    });
    (status_of(kind), Json(body)).into_response()
}

fn plain(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "error": message }))).into_response()
}

fn failure(error: PoolError) -> Response {
    match error {
        PoolError::Refused(refused) => refusal(refused.kind, &refused.message),
        PoolError::Unavailable(message) => plain(StatusCode::SERVICE_UNAVAILABLE, &message),
    }
}

fn answer<T: Serialize>(result: Result<T, PoolError>) -> Answer {
    result
        .map(|value| Json(value).into_response())
        .map_err(failure)
}

/// The pool, or the refusal that says it is off.
fn pool(state: &Shared) -> Result<&Pool, Response> {
    state.pool().ok_or_else(|| {
        refusal(
            PoolRefusalKind::Disabled,
            "the machine pool is off: it needs [pool] enabled = true and [auth] mode = \"token\" or \"oidc\"",
        )
    })
}

/// The body read as `T`.
fn body<T: DeserializeOwned>(bytes: &Bytes) -> Result<T, Response> {
    serde_json::from_slice(bytes).map_err(|error| {
        refusal(
            PoolRefusalKind::Invalid,
            &format!("the body is not what this route takes: {error}"),
        )
    })
}

/// The person calling an operator's route. A browser session must send its
/// CSRF token in `X-CSRF-Token`, from this site; the use case checks the
/// role and audits.
pub(crate) fn person(caller: &Caller, headers: &HeaderMap) -> Result<Principal, Response> {
    let Some(principal) = caller.principal.clone().filter(|_| caller.is_person()) else {
        return Err(plain(
            StatusCode::UNAUTHORIZED,
            "sign in with an operator's API token",
        ));
    };
    if caller.via == Via::Session {
        let sent = headers
            .get(CSRF_HEADER)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default();
        if !same_origin(headers) || !caller.csrf_matches(sent) {
            return Err(plain(
                StatusCode::FORBIDDEN,
                "a browser session must send its CSRF token in X-CSRF-Token",
            ));
        }
    }
    Ok(principal)
}

/// The machine calling one of its own routes.
fn machine(caller: &Caller) -> Result<MachineId, Response> {
    caller.machine.ok_or_else(|| {
        plain(
            StatusCode::FORBIDDEN,
            "only a machine of the pool, with its own credential, may call this route",
        )
    })
}

fn number(text: &str, what: &str) -> Result<u64, Response> {
    text.parse::<u64>().map_err(|_| {
        refusal(
            PoolRefusalKind::Invalid,
            &format!("{what} must be a number, not \"{}\"", text.escape_default()),
        )
    })
}

fn machine_id(text: &str) -> Result<MachineId, Response> {
    number(text, "a machine's id").map(MachineId)
}

fn task_id(text: &str) -> Result<TaskId, Response> {
    number(text, "a task's id").map(TaskId)
}

// ------------------------------------------------------------- operators

/// `POST /api/v1/pool/enrolments`.
pub(crate) async fn create_enrolment(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    bytes: Bytes,
) -> Answer {
    let pool = pool(&state)?;
    let principal = person(&caller, &headers)?;
    let request = if bytes.is_empty() {
        CreateEnrolment::default()
    } else {
        body(&bytes)?
    };
    answer(pool.create_enrolment(&principal, request).await)
}

/// `GET /api/v1/pool/machines`.
pub(crate) async fn machines(State(state): State<Shared>) -> Answer {
    match state.pool() {
        Some(pool) => answer(pool.machines().await),
        None => Ok(Json(MachineList {
            enabled: false,
            machines: Vec::new(),
        })
        .into_response()),
    }
}

/// `GET /api/v1/pool/machines/{id}`.
pub(crate) async fn machine_view(State(state): State<Shared>, Path(id): Path<String>) -> Answer {
    let pool = pool(&state)?;
    answer(pool.machine(machine_id(&id)?).await)
}

/// `DELETE /api/v1/pool/machines/{id}`.
pub(crate) async fn remove_machine(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Answer {
    let pool = pool(&state)?;
    let principal = person(&caller, &headers)?;
    answer(pool.remove_machine(&principal, machine_id(&id)?).await)
}

/// `POST /api/v1/pool/machines/{id}/drain`.
pub(crate) async fn drain(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(id): Path<String>,
    bytes: Bytes,
) -> Answer {
    let pool = pool(&state)?;
    let principal = person(&caller, &headers)?;
    let request: DrainRequest = body(&bytes)?;
    answer(pool.drain(&principal, machine_id(&id)?, request).await)
}

/// `PUT /api/v1/pool/machines/{id}/labels`.
pub(crate) async fn labels(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(id): Path<String>,
    bytes: Bytes,
) -> Answer {
    let pool = pool(&state)?;
    let principal = person(&caller, &headers)?;
    let request: LabelsRequest = body(&bytes)?;
    answer(pool.set_labels(&principal, machine_id(&id)?, request).await)
}

/// `POST /api/v1/tasks`.
pub(crate) async fn submit(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    bytes: Bytes,
) -> Answer {
    let pool = pool(&state)?;
    let principal = person(&caller, &headers)?;
    let request: TaskRequest = body(&bytes)?;
    answer(pool.submit(&principal, request).await)
}

/// `GET /api/v1/tasks`.
pub(crate) async fn tasks(State(state): State<Shared>, Query(query): Query<TasksQuery>) -> Answer {
    let Some(pool) = state.pool() else {
        return Ok(Json(TaskList {
            enabled: false,
            tasks: Vec::new(),
            next: None,
        })
        .into_response());
    };
    let limit = query.limit.unwrap_or(TASKS_PAGE);
    answer(pool.tasks(query.active, query.before, limit).await)
}

/// `GET /api/v1/tasks/{id}`.
pub(crate) async fn task(State(state): State<Shared>, Path(id): Path<String>) -> Answer {
    let pool = pool(&state)?;
    answer(pool.task(task_id(&id)?).await)
}

/// `GET /api/v1/tasks/{id}/logs`.
pub(crate) async fn task_logs(
    State(state): State<Shared>,
    Path(id): Path<String>,
    Query(query): Query<LogsQuery>,
) -> Answer {
    let pool = pool(&state)?;
    let after = query
        .cursor()
        .map_err(|error| refusal(PoolRefusalKind::Invalid, &error.to_string()))?;
    let limit = query.limit.unwrap_or(LOGS_PAGE);
    answer(pool.task_logs(task_id(&id)?, after, limit).await)
}

/// `POST /api/v1/tasks/{id}/cancel`.
pub(crate) async fn cancel(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Answer {
    let pool = pool(&state)?;
    let principal = person(&caller, &headers)?;
    answer(pool.cancel(&principal, task_id(&id)?).await)
}

/// `POST /api/v1/tasks/{id}/retry`.
pub(crate) async fn retry(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Answer {
    let pool = pool(&state)?;
    let principal = person(&caller, &headers)?;
    answer(pool.retry(&principal, task_id(&id)?).await)
}

// ------------------------------------------------------------- machines

/// `POST /api/v1/pool/join`: the enrolment token in the body is the proof.
pub(crate) async fn join(State(state): State<Shared>, bytes: Bytes) -> Answer {
    let pool = pool(&state)?;
    let request: JoinRequest = body(&bytes)?;
    answer(pool.join(request).await)
}

/// `POST /api/v1/pool/session`.
pub(crate) async fn session(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    bytes: Bytes,
) -> Answer {
    let pool = pool(&state)?;
    let id = machine(&caller)?;
    let request: SessionRequest = body(&bytes)?;
    answer(pool.open_session(id, request).await)
}

/// `POST /api/v1/pool/heartbeat`.
pub(crate) async fn heartbeat(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    bytes: Bytes,
) -> Answer {
    let pool = pool(&state)?;
    let id = machine(&caller)?;
    let request: HeartbeatRequest = body(&bytes)?;
    answer(pool.heartbeat(id, request).await)
}

/// `POST /api/v1/pool/work`: waits at most `[pool.timing] poll_seconds`.
pub(crate) async fn work(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    bytes: Bytes,
) -> Answer {
    let pool = pool(&state)?;
    let id = machine(&caller)?;
    let request: WorkRequest = body(&bytes)?;
    answer(pool.work(id, request).await)
}

/// `POST /api/v1/pool/attempts/start`.
pub(crate) async fn start(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    bytes: Bytes,
) -> Answer {
    let pool = pool(&state)?;
    let id = machine(&caller)?;
    let request: StartRequest = body(&bytes)?;
    answer(pool.start(id, request).await)
}

/// `POST /api/v1/pool/attempts/logs`.
pub(crate) async fn logs(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    bytes: Bytes,
) -> Answer {
    let pool = pool(&state)?;
    let id = machine(&caller)?;
    let request: LogsRequest = body(&bytes)?;
    answer(pool.append_logs(id, request).await)
}

/// `POST /api/v1/pool/attempts/report`.
pub(crate) async fn report(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    bytes: Bytes,
) -> Answer {
    let pool = pool(&state)?;
    let id = machine(&caller)?;
    let request: ReportRequest = body(&bytes)?;
    answer(pool.report(id, request).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_gets_the_status_of_its_kind() {
        for (kind, status) in [
            (PoolRefusalKind::Disabled, StatusCode::NOT_FOUND),
            (PoolRefusalKind::Invalid, StatusCode::BAD_REQUEST),
            (PoolRefusalKind::Policy, StatusCode::FORBIDDEN),
            (PoolRefusalKind::Enrolment, StatusCode::FORBIDDEN),
            (PoolRefusalKind::NotCurrent, StatusCode::CONFLICT),
            (PoolRefusalKind::OldIncarnation, StatusCode::CONFLICT),
            (PoolRefusalKind::State, StatusCode::CONFLICT),
            (PoolRefusalKind::Conflict, StatusCode::CONFLICT),
            (PoolRefusalKind::NotFound, StatusCode::NOT_FOUND),
        ] {
            assert_eq!(status_of(kind), status, "{kind:?}");
        }
    }

    /// The server reads the queries the clients write with the same type,
    /// and refuses with the contract's own body.
    #[tokio::test]
    async fn the_contract_types_are_what_goes_over_the_wire() {
        let tasks = TasksQuery {
            active: true,
            before: Some(TaskId(9)),
            limit: Some(20),
        };
        let uri: axum::http::Uri = format!("/api/v1/tasks?{}", tasks.query_string())
            .parse()
            .unwrap();
        let Query(read) = Query::<TasksQuery>::try_from_uri(&uri).unwrap();
        assert_eq!(read, tasks);
        let logs = LogsQuery::after(Some(paapeos_core::pool::LogCursor {
            generation: 2,
            seq: 5,
        }));
        let uri: axum::http::Uri = format!("/x?{}", logs.query_string()).parse().unwrap();
        let Query(read) = Query::<LogsQuery>::try_from_uri(&uri).unwrap();
        assert_eq!(read, logs);

        let response = refusal(PoolRefusalKind::NotCurrent, "not the current attempt");
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 16)
            .await
            .unwrap();
        let body: PoolRefusalBody = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body.error, "not the current attempt");
        assert_eq!(body.refusal.kind, PoolRefusalKind::NotCurrent);
    }

    #[test]
    fn ids_are_numbers() {
        assert_eq!(task_id("42").unwrap(), TaskId(42));
        assert_eq!(machine_id("7").unwrap(), MachineId(7));
        let refused = task_id("../7").unwrap_err();
        assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
    }
}
