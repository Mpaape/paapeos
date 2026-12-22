//! The settings (ADR 30): their pages, drawn from the screens the use case
//! builds, and their JSON. Every change goes through the action catalog.

use crate::auth::Caller;
use crate::{page, render, Shared};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Json, Response};
use axum::Extension;
use paapeos_core::model::Role;
use paapeos_core::presentation::ui::Target;
use paapeos_core::settings::{view, Origin, SettingsPart};
use serde_json::json;

/// `GET /settings`: every part.
pub(crate) async fn settings_index(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    let cx = state.ctx(&headers, &caller, None);
    let asker = caller.asker();
    let tx = state.texts_as(cx.lang, &asker);
    let (status, screen) = state.service.settings_screen(&tx, None, None).await;
    let status = StatusCode::from_u16(status).unwrap_or(StatusCode::OK);
    (status, page(render::screen(&cx, &screen))).into_response()
}

async fn place(
    state: &Shared,
    caller: &Caller,
    headers: &HeaderMap,
    part: &str,
    item: Option<String>,
) -> Response {
    let cx = state.ctx(headers, caller, None);
    let Some(part) = SettingsPart::from_slug(part) else {
        return (StatusCode::NOT_FOUND, page(crate::views::not_found(&cx))).into_response();
    };
    let asker = caller.asker();
    let tx = state.texts_as(cx.lang, &asker);
    let target = Target::Settings { part, item };
    match crate::controllers::pages::place_screen(state, caller, &tx, &target).await {
        Some((status, screen)) => (status, page(render::screen(&cx, &screen))).into_response(),
        None => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

/// `GET /settings/{part}`.
pub(crate) async fn settings_part(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(part): Path<String>,
) -> Response {
    place(&state, &caller, &headers, &part, None).await
}

/// `GET /settings/{part}/{item}`.
pub(crate) async fn settings_item(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path((part, item)): Path<(String, String)>,
) -> Response {
    place(&state, &caller, &headers, &part, Some(item)).await
}

/// Whether `caller` may read the settings: a viewer or an operator who
/// signed in (an agent's credential too), never a member.
fn reader(caller: &Caller) -> bool {
    caller
        .principal
        .as_ref()
        .is_some_and(|principal| principal.role >= Role::Viewer && principal.role.may_read())
}

/// Roster details are for an operator person, never a viewer or a program.
fn roster_reader(caller: &Caller) -> bool {
    caller.is_person()
        && caller
            .principal
            .as_ref()
            .is_some_and(|principal| principal.role.may_act())
}

fn roster_key_visible(key: &str, roster_reader: bool) -> bool {
    roster_reader || !paapeos_core::settings::names_people(key)
}

fn refused() -> Response {
    (
        StatusCode::FORBIDDEN,
        Json(json!({
            "kind": "forbidden",
            "message": "settings are read by viewers and operators who signed in",
            "error": "settings are read by viewers and operators who signed in",
        })),
    )
        .into_response()
}

/// `GET /api/v1/settings`: the version, every key that can be changed
/// here with its value now, its origin and the file's value, and why the
/// overlay is not applied when it is not. Never a secret: there is none.
pub(crate) async fn api_settings(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
) -> Response {
    if !reader(&caller) {
        return refused();
    }
    let Some(settings) = state.service.settings() else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "kind": "not_configured", "message": "settings are not kept on this server", "error": "settings are not kept on this server" })),
        )
            .into_response();
    };
    // Without the services hidden from this caller (ADR 49).
    let asker = caller.asker();
    let service = state.service.administered_by(&asker);
    let current = service.cut_version(settings.current());
    let merged = service.cut_settings(settings.merged());
    let ignored = service.cut_reason(settings.ignored());
    let roster_reader = roster_reader(&caller);
    let now = view(&merged);
    let file = view(&service.cut_settings(settings.file().clone()));
    let keys: std::collections::BTreeSet<String> = now
        .keys()
        .chain(file.keys())
        .cloned()
        .chain(current.overlay.keys())
        .filter(|key| roster_key_visible(key, roster_reader) && service.names_setting(key))
        .collect();
    let values: Vec<serde_json::Value> = keys
        .into_iter()
        .map(|key| {
            let origin = current.overlay.origin(settings.file(), &key);
            json!({
                "value": now.get(&key),
                "origin": origin,
                "file": file.get(&key),
                "key": key,
            })
        })
        .collect();
    let changed: Vec<String> = current
        .overlay
        .keys()
        .into_iter()
        .filter(|key| roster_key_visible(key, roster_reader) && service.names_setting(key))
        .collect();
    Json(json!({
        "version": current.version,
        "enabled": settings.policy().enabled,
        "applied": ignored.is_none(),
        "ignored": ignored,
        "changed": changed,
        "values": values,
        "saved_at": (current.version > 0).then(|| paapeos_core::model::time::rfc3339(current.at)),
        "saved_by": (current.version > 0).then_some(current.by),
        "origins": [Origin::Default, Origin::File, Origin::Here],
    }))
    .into_response()
}

/// `GET /api/v1/settings/history`: the versions kept, newest first.
pub(crate) async fn api_history(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
) -> Response {
    if !reader(&caller) {
        return refused();
    }
    let Some(settings) = state.service.settings() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let asker = caller.asker();
    let service = state.service.administered_by(&asker);
    let roster_reader = roster_reader(&caller);
    match settings.history().await {
        Ok(versions) => Json(json!({
            "current": settings.current().version,
            "versions": versions.iter().map(|v| json!({
                "version": v.version,
                "at": paapeos_core::model::time::rfc3339(v.at),
                "by": v.by,
                "keys": v.keys.iter().filter(|key| roster_key_visible(key, roster_reader) && service.names_setting(key)).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
        }))
        .into_response(),
        Err(error) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "kind": "unavailable", "message": error.to_string(), "error": error.to_string() })),
        )
            .into_response(),
    }
}
