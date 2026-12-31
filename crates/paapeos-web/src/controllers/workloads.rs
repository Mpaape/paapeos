//! One workload, wherever it runs (ADR 24): its screen, its diagnosis and
//! its logs. The use cases check who may read what and audit the logs;
//! these controllers turn their answers into responses.

use crate::auth::Caller;
use crate::{page, render, Shared};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use paapeos_app::screens::workload::{self as screen, Logs};
use paapeos_app::workloads::WorkloadError;
use paapeos_core::model::{Module, WorkloadRef};
use paapeos_core::workload::LogLimits;
use serde::Deserialize;
use serde_json::json;

/// `?tail=`: how many of the last lines; at most [`LogLimits::MAX_LINES`].
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct LogsQuery {
    #[serde(default)]
    tail: Option<usize>,
}

/// `?logs=`: on the page, how many lines an operator asked to see.
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct PageQuery {
    #[serde(default)]
    logs: Option<usize>,
}

/// The HTTP status that says why a workload could not be read.
pub(crate) fn status_of(error: &WorkloadError) -> StatusCode {
    match error {
        WorkloadError::Invalid(_) => StatusCode::BAD_REQUEST,
        WorkloadError::NotFound(_) => StatusCode::NOT_FOUND,
        WorkloadError::Forbidden(_) => StatusCode::FORBIDDEN,
        WorkloadError::NotAudited(_) => StatusCode::SERVICE_UNAVAILABLE,
        WorkloadError::Failed(failure) if failure.kind.is_transient() => {
            StatusCode::GATEWAY_TIMEOUT
        }
        _ => StatusCode::BAD_GATEWAY,
    }
}

fn error(problem: &WorkloadError) -> Response {
    (
        status_of(problem),
        Json(json!({ "error": problem.to_string() })),
    )
        .into_response()
}

/// The screen of `workload` from its diagnosis, and for an operator who asks
/// for them (`logs`), its last lines too: the same for the page without
/// script and for a place a front end opens.
pub(crate) async fn screen_of(
    state: &Shared,
    caller: &Caller,
    tx: &paapeos_app::screens::Texts<'_>,
    workload: &WorkloadRef,
    asked: Option<usize>,
) -> (StatusCode, paapeos_core::presentation::ui::Screen) {
    let diagnosis = state.service.diagnose(workload).await;
    let operator = caller
        .principal
        .as_ref()
        .filter(|principal| principal.role.may_act() && caller.is_person());
    let read;
    let logs = match (operator, asked) {
        (None, _) => Logs::NotForYou,
        (Some(_), None) => Logs::Offer(format!(
            "{}?logs={}",
            workload.page_path(),
            LogLimits::DEFAULT_LINES
        )),
        (Some(principal), Some(tail)) => {
            read = state
                .service
                .workload_logs(principal, workload, LogLimits::tail(Some(tail)))
                .await;
            Logs::Read(&read)
        }
    };
    let status = diagnosis.as_ref().err().map_or(StatusCode::OK, status_of);
    let screen = screen::workload(tx, workload, &diagnosis, logs);
    (status, screen)
}

/// `GET /workloads/{source}/{scope}/{name}`: why it is, or is not,
/// running; for an operator who asks (`?logs=`), its last lines too.
pub(crate) async fn screen_page(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path((source, scope, name)): Path<(String, String, String)>,
    Query(query): Query<PageQuery>,
) -> Response {
    let cx = state.ctx(&headers, &caller, Some(Module::Infra));
    let asker = caller.asker();
    let tx = state.texts_as(cx.lang, &asker);
    let workload = WorkloadRef::new(source, scope, name);
    // Reading logs is audited and spends the operator's actions: another
    // site must not make their browser do it (an image, a link it follows).
    let asked = query.logs.filter(|_| not_from_another_site(&headers));
    let (status, screen) = screen_of(&state, &caller, &tx, &workload, asked).await;
    (status, page(render::screen(&cx, &screen))).into_response()
}

/// Whether the browser says the request comes from this site or from the
/// person (a typed address, a bookmark); a client that does not say is not
/// a browser fetching for another site.
fn not_from_another_site(headers: &HeaderMap) -> bool {
    headers
        .get("sec-fetch-site")
        .and_then(|value| value.to_str().ok())
        .is_none_or(|site| matches!(site, "same-origin" | "none"))
}

/// `GET /api/v1/workloads/{source}/{scope}/{name}`: the diagnosis.
pub(crate) async fn api_diagnose(
    State(state): State<Shared>,
    Path((source, scope, name)): Path<(String, String, String)>,
) -> Response {
    let workload = WorkloadRef::new(source, scope, name);
    match state.service.diagnose(&workload).await {
        Ok(diagnosis) => Json(diagnosis).into_response(),
        Err(problem) => error(&problem),
    }
}

/// `GET /api/v1/workloads/{source}/{scope}/{name}/logs?tail=200`: an
/// operator's token or session; bounded, redacted and audited.
pub(crate) async fn api_logs(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    Path((source, scope, name)): Path<(String, String, String)>,
    Query(query): Query<LogsQuery>,
) -> Response {
    let Some(principal) = caller.principal.as_ref().filter(|_| caller.is_person()) else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "sign in with an operator's API token" })),
        )
            .into_response();
    };
    let workload = WorkloadRef::new(source, scope, name);
    match state
        .service
        .workload_logs(principal, &workload, LogLimits::tail(query.tail))
        .await
    {
        Ok(logs) => Json(logs).into_response(),
        Err(problem) => error(&problem),
    }
}
