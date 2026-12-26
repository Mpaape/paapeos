//! The public contract, served (ADR 21): the version and features, the JSON
//! Schema of the public types, the reference pages, and what can go wrong
//! (ADR 60).

use super::applications;
use crate::auth::Caller;
use crate::reach::Arrival;
use crate::{lang_from, Shared};
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use paapeos_core::contract::{self, ApiVersion, ErrorEnvelope};
use paapeos_core::failure::{Client, FailureKind, Remedy};
use serde_json::{json, Map, Value};

/// `GET /api/v1/version`: the server, the contract's major version, the
/// oldest client served in full, the features, and the version of the Android
/// client it hands out.
pub(crate) async fn version(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    Extension(arrived): Extension<Arrival>,
    headers: HeaderMap,
) -> Json<ApiVersion> {
    let version = ApiVersion {
        android: applications::for_android(&state, &caller, &headers, arrived).await,
        ..ApiVersion::current(state.version)
    };
    Json(match state.auth.takes_passwords() {
        true => version.with(contract::feature::PASSWORD),
        false => version,
    })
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

/// `GET /api/v1/failures`: the kinds of failure with their sentences and
/// what to do, so that no client keeps the rules of the core. A client
/// keeps the answer for when the server is the one that fails.
pub(crate) async fn failures(State(state): State<Shared>, headers: HeaderMap) -> Json<Value> {
    let lang = lang_from(&headers, state.server.default_lang);
    let t = |key: &str| state.i18n.t(lang, key).to_string();
    let kinds: Vec<Value> = FailureKind::ALL
        .into_iter()
        .map(|kind| {
            json!({
                "kind": kind,
                "letters": kind.letters(),
                "remedies": kind.remedies(),
                "recovers": kind.recovers(),
                "title": t(&format!("failure.{}.title", kind.slug())),
                "text": t(&format!("failure.{}.text", kind.slug())),
            })
        })
        .collect();
    let mut labels: Map<String, Value> = Remedy::ALL
        .into_iter()
        .map(|remedy| {
            let slug = remedy.slug();
            (slug.to_string(), t(&format!("failure.do.{slug}")).into())
        })
        .collect();
    for name in ["details", "report", "send"] {
        labels.insert(name.to_string(), t(&format!("failure.do.{name}")).into());
    }
    Json(json!({
        "kinds": kinds,
        "statuses": statuses(),
        "clients": Client::ALL
            .into_iter()
            .map(|client| (name_of(client), client.letter().to_string().into()))
            .collect::<Map<String, Value>>(),
        "do": labels,
        "empty": t("failure.empty"),
        "slow": t("failure.slow"),
        "code": t("failure.code"),
        "reports": true,
        "sent": t("failure.sent"),
        "version": state.version,
    }))
}

/// The kind of each HTTP status: one per class (`4xx`), and the statuses
/// that differ from their class by themselves.
fn statuses() -> Map<String, Value> {
    let mut statuses = Map::new();
    for class in 1..=5_u16 {
        let usual = FailureKind::from_status(class * 100 + 99);
        statuses.insert(format!("{class}xx"), json!(usual));
        for status in class * 100..class * 100 + 99 {
            let kind = FailureKind::from_status(status);
            if kind != usual {
                statuses.insert(status.to_string(), json!(kind));
            }
        }
    }
    statuses
}

/// A client's name in JSON.
fn name_of(client: Client) -> String {
    json!(client).as_str().unwrap_or_default().to_string()
}
