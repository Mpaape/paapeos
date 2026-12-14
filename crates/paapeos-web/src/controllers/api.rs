//! The JSON API: what each page shows, as data. Native clients and agents use it.

use crate::{routes, Shared};
use axum::extract::State;
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::Json;
use paapeos_app::{
    Code, Infra, MachineLearning, Media, Monitoring, Network, Overview, Storage, Vault,
};
use paapeos_core::model::{Agent, App};
use paapeos_core::service::{AdapterInfo, ServiceStatus};
use paapeos_core::Section;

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

pub(crate) async fn api_adapters(State(state): State<Shared>) -> Json<Vec<AdapterInfo>> {
    Json(state.adapters.clone())
}

pub(crate) async fn api_version(State(state): State<Shared>) -> Json<serde_json::Value> {
    Json(serde_json::json!({ "name": "paapeos", "version": state.version }))
}

/// Everything an agent needs to work on this lab, as one Markdown document.
pub(crate) async fn api_context(State(state): State<Shared>) -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/markdown; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        state.context_document().await,
    )
        .into_response()
}

/// The route catalog: every route this server answers.
pub(crate) async fn api_routes() -> Json<serde_json::Value> {
    Json(routes::as_json())
}
