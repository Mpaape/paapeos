//! The JSON API: what each page shows, as data. Native clients and agents use it.

use crate::auth::Caller;
use crate::context::Detail;
use crate::{lang_from, routes, Shared};
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Extension;
use axum::Json;
use paapeos_app::{
    Code, Infra, MachineLearning, Media, Monitoring, Network, Networking, Overview, Storage, Vault,
};
use paapeos_core::config::HostEntry;
use paapeos_core::model::{Agent, App, AuditEvent, Module};
use paapeos_core::service::{AdapterInfo, ServiceStatus};
use paapeos_core::Section;
use serde::Deserialize;

pub(crate) async fn api_overview(State(state): State<Shared>) -> Json<Overview> {
    Json(state.service.overview().await)
}

pub(crate) async fn api_apps(State(state): State<Shared>) -> Json<Section<Vec<App>>> {
    Json(state.service.apps().await)
}

pub(crate) async fn api_media(State(state): State<Shared>) -> Json<Media> {
    Json(state.service.media().await)
}

pub(crate) async fn api_code(State(state): State<Shared>) -> Json<Code> {
    Json(state.service.code().await)
}

pub(crate) async fn api_agents(State(state): State<Shared>) -> Json<Section<Vec<Agent>>> {
    Json(state.service.agents().await)
}

pub(crate) async fn api_network(State(state): State<Shared>) -> Json<Network> {
    Json(state.service.network().await)
}

pub(crate) async fn api_networking(State(state): State<Shared>) -> Json<Networking> {
    Json(state.service.networking().await)
}

pub(crate) async fn api_infra(State(state): State<Shared>) -> Json<Infra> {
    Json(state.service.infra().await)
}

pub(crate) async fn api_storage(State(state): State<Shared>) -> Json<Storage> {
    Json(state.service.storage().await)
}

pub(crate) async fn api_monitoring(State(state): State<Shared>) -> Json<Monitoring> {
    Json(state.service.monitoring().await)
}

pub(crate) async fn api_machine_learning(State(state): State<Shared>) -> Json<MachineLearning> {
    Json(state.service.machine_learning().await)
}

pub(crate) async fn api_vault(State(state): State<Shared>) -> Json<Vault> {
    Json(state.service.vault().await)
}

pub(crate) async fn api_services(State(state): State<Shared>) -> Json<Vec<ServiceStatus>> {
    Json(state.service.services().await)
}

#[derive(Deserialize)]
pub(crate) struct Projection {
    view: Option<paapeos_core::topology::Layer>,
    page: Option<usize>,
}

impl Projection {
    async fn load(&self, state: &Shared) -> paapeos_core::topology::Topology {
        let mut map = state.service.topology(&state.config).await;
        if let Some(layer) = self.view {
            map.select(layer);
        }
        map
    }
}

/// The observed and declared infrastructure graph.
pub(crate) async fn topology(
    State(state): State<Shared>,
    Query(filter): Query<Projection>,
) -> Json<paapeos_core::topology::Topology> {
    Json(filter.load(&state).await)
}

pub(crate) async fn topology_screen(
    Query(filter): Query<Projection>,
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Json<paapeos_core::presentation::ui::Screen> {
    let lang = lang_from(&headers, state.server.default_lang);
    let tx = state.texts(lang, caller.principal.as_ref());
    let map = filter.load(&state).await;
    let pages = map
        .links
        .len()
        .div_ceil(paapeos_app::screens::topology::LINKS_PER_PAGE)
        .max(1);
    let page = filter
        .page
        .unwrap_or(1)
        .max(1)
        .saturating_sub(1)
        .min(pages - 1);
    Json(paapeos_app::screens::topology::screen_page(
        &tx,
        &map,
        filter.view.is_some(),
        page,
    ))
}

/// The machines and devices of the installation, as the owner declared them.
pub(crate) async fn api_inventory(State(state): State<Shared>) -> Json<Vec<HostEntry>> {
    Json(state.config.inventory.clone())
}

pub(crate) async fn api_adapters(State(state): State<Shared>) -> Json<Vec<AdapterInfo>> {
    Json(state.adapters.clone())
}

/// One module's screen as blocks, already translated: what any front end
/// needs to draw it without knowing the module or the services behind it.
pub(crate) async fn api_ui(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    Path(slug): Path<String>,
    headers: HeaderMap,
) -> Response {
    let Some(module) = Module::from_slug(&slug) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if !state.service.shows(module, caller.principal.as_ref()) {
        return not_shown();
    }
    let lang = lang_from(&headers, state.server.default_lang);
    let asker = caller.asker();
    let texts = state.texts_as(lang, &asker);
    let ago = read_again(&state, module);
    aged(
        ago,
        Json(state.service.screen(module, &texts).await).into_response(),
    )
}

/// How many seconds old what `module` shows is, when it is shown from its
/// last reading: it is read again behind the answer.
pub(crate) fn read_again(state: &Shared, module: Module) -> Option<u64> {
    (module == Module::Security)
        .then(|| state.service.read_security_again())
        .flatten()
}

/// `answer` with the `Age` of what it says, when it has one: whoever draws it
/// asks again soon.
fn aged(ago: Option<u64>, mut answer: Response) -> Response {
    if let Some(ago) = ago {
        answer.headers_mut().insert(header::AGE, ago.into());
    }
    answer
}

/// What [`api_qr`] draws.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct QrText {
    text: String,
}

/// The longest body [`api_qr`] reads.
const QR_BODY_MAX: usize = 2048;

/// `POST /api/v1/qr`: the QR code of a text, for a front end that shows a
/// secret to a camera. The text is drawn and forgotten: nothing is logged,
/// audited or kept, and no cache keeps the answer.
pub(crate) async fn api_qr(
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    if let Err(response) = crate::controllers::pool::person(&caller, &headers) {
        return response;
    }
    let refused = |status: StatusCode, why: &str| {
        (status, Json(serde_json::json!({ "error": why }))).into_response()
    };
    if body.len() > QR_BODY_MAX {
        return refused(StatusCode::PAYLOAD_TOO_LARGE, "at most 2 KiB");
    }
    // The problem is not repeated: it could quote the secret.
    let Ok(asked) = serde_json::from_slice::<QrText>(&body) else {
        return refused(StatusCode::BAD_REQUEST, "expected {\"text\": \"…\"}");
    };
    let Some((side, path)) = crate::qr::squares(&asked.text) else {
        return refused(StatusCode::PAYLOAD_TOO_LARGE, "too long for a code");
    };
    (
        [(header::CACHE_CONTROL, "no-store")],
        Json(serde_json::json!({ "side": side, "path": path })),
    )
        .into_response()
}

/// `POST /api/v1/ui/open`: the screen of a place a screen leads to (a
/// [`Target`](paapeos_core::presentation::ui::Target) of a card or a
/// cell), sent back as the screen carried it, so a front end needs no
/// address of its own. Translated by `Accept-Language`; the status says
/// how it went (a form a viewer may not use is `403`, with the screen).
pub(crate) async fn api_open(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let target: paapeos_core::presentation::ui::Target = match serde_json::from_slice(&body) {
        Ok(target) => target,
        Err(problem) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "error": format!("expected a place, such as {{\"kind\": \"task\", \"task\": 7}}: {problem}") })),
            )
                .into_response()
        }
    };
    if !target.audience().admits(caller.principal.as_ref()) {
        return not_shown();
    }
    let lang = lang_from(&headers, state.server.default_lang);
    let asker = caller.asker();
    let texts = state.texts_as(lang, &asker);
    if let paapeos_core::presentation::ui::Target::Programs = target {
        // The one place that depends on what it is read on.
        let reader = crate::controllers::device::reader(&headers);
        let shell = state.server.shell;
        let screen = state.service.programs_screen(&texts, reader, shell).await;
        return Json(screen).into_response();
    }
    let ago = match &target {
        paapeos_core::presentation::ui::Target::Module { module } => read_again(&state, *module),
        paapeos_core::presentation::ui::Target::SecurityService { .. } => {
            read_again(&state, Module::Security)
        }
        _ => None,
    };
    match crate::controllers::pages::place_screen(&state, &caller, &texts, &target).await {
        Some((status, screen)) => aged(ago, (status, Json(screen)).into_response()),
        None => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "this server does not know that place" })),
        )
            .into_response(),
    }
}

/// `403`: the caller is not in the audience of what was asked (ADR 22).
pub(crate) fn not_shown() -> Response {
    (
        StatusCode::FORBIDDEN,
        Json(serde_json::json!({ "error": "this is not shown to the caller's role" })),
    )
        .into_response()
}

#[derive(Deserialize)]
pub(crate) struct Limit {
    limit: Option<usize>,
}

/// Who the caller is, as the server sees them.
pub(crate) async fn api_whoami(Extension(caller): Extension<Caller>) -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "mode": caller.mode.slug(),
        "signed_in": caller.principal.is_some(),
        "name": caller.principal.as_ref().map(|p| p.name.as_str()),
        "role": caller.principal.as_ref().map(|p| p.role.slug()),
        "kind": caller.kind,
        "via": caller.via,
    }))
}

/// The audit log, newest first: their own actions alone for a caller some
/// service, app or link is hidden from (ADR 49).
pub(crate) async fn api_audit(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    Query(query): Query<AuditQuery>,
) -> Json<Section<Vec<AuditEvent>>> {
    let limit = query.limit.unwrap_or(100).clamp(1, 1000);
    let filter = paapeos_core::model::AuditFilter {
        actor: query.actor,
        action: query.action,
        target: query.target,
        since: query.since,
        outcome: query.outcome,
    };
    Json(
        state
            .service
            .audit_for(&caller.asker(), &filter, limit)
            .await,
    )
}

/// The query of `/api/v1/audit`: how many, and what to keep (see
/// [`paapeos_core::model::AuditFilter`]).
#[derive(Deserialize)]
pub(crate) struct AuditQuery {
    limit: Option<usize>,
    actor: Option<String>,
    action: Option<String>,
    target: Option<String>,
    since: Option<String>,
    outcome: Option<String>,
}

/// One service's health samples, newest first.
pub(crate) async fn api_history(
    State(state): State<Shared>,
    Path(service): Path<String>,
    Query(query): Query<Limit>,
) -> Response {
    let limit = query.limit.unwrap_or(1440).clamp(1, 10_000);
    match state.service.history(&service, limit).await {
        Some(history) => Json(history).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// How much of the context document to answer with.
#[derive(Deserialize)]
pub(crate) struct ContextQuery {
    #[serde(default)]
    detail: Detail,
}

/// Everything an agent needs to work on this lab, as one Markdown document.
pub(crate) async fn api_context(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    Query(query): Query<ContextQuery>,
) -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/markdown; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        state
            .context_document(caller.principal.as_ref(), query.detail)
            .await,
    )
        .into_response()
}

/// The route catalog: every route this server answers.
pub(crate) async fn api_routes() -> Json<serde_json::Value> {
    Json(routes::as_json())
}
