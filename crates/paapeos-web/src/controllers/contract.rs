//! The public contract, served (ADR 21): the version and features, the JSON
//! Schema of the public types, and the reference pages.

use crate::Shared;
use axum::extract::{Path, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use paapeos_core::contract::{self, ApiVersion, ErrorEnvelope};
use serde_json::{json, Value};

/// `GET /api/v1/version`: the server, the contract's major version, the
/// oldest client served in full, and the features.
pub(crate) async fn version(State(state): State<Shared>) -> Json<ApiVersion> {
    Json(ApiVersion::current(state.version))
}

/// `GET /api/v1/schema`: the JSON Schema of the public types.
pub(crate) async fn schema() -> Json<Value> {
    Json(contract::schema())
}

/// `GET /api/v1/docs`: every reference page, without its text.
pub(crate) async fn docs() -> Json<Value> {
    Json(json!({
        "pages": paapeos_docs::PAGES
            .iter()
            .map(|page| json!({ "slug": page.slug, "title": page.title }))
            .collect::<Vec<_>>()
    }))
}

/// `GET /api/v1/docs/{slug}`: one reference page, as Markdown.
pub(crate) async fn doc(Path(slug): Path<String>) -> Response {
    match paapeos_docs::page(&slug) {
        Some(page) => (
            [(header::CONTENT_TYPE, "text/markdown; charset=utf-8")],
            page.text,
        )
            .into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(ErrorEnvelope {
                error: "no reference page has this name; GET /api/v1/docs lists them".to_string(),
                kind: Some("not_found".to_string()),
                message: None,
                field: Some("slug".to_string()),
            }),
        )
            .into_response(),
    }
}
