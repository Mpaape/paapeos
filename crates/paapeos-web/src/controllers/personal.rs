//! Personal sections (ADR 25): a declared section that shows a personal
//! capability. The use case checks the section's audience; these routes
//! only pass on who is asking. Nothing here logs what a section holds.

use crate::auth::Caller;
use crate::{lang_from, Shared};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use paapeos_app::personal::PersonalRefusal;
use paapeos_core::model::Module;
use paapeos_core::personal::readers::Reader;
use paapeos_core::presentation::i18n::Lang;
use paapeos_core::presentation::ui::{Block, Screen, Tone};
use serde_json::json;

/// The status of a refusal.
pub(crate) fn status_of(refusal: PersonalRefusal) -> StatusCode {
    match refusal {
        PersonalRefusal::NothingShown => StatusCode::NOT_FOUND,
        PersonalRefusal::Private => StatusCode::FORBIDDEN,
    }
}

fn error(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "error": message }))).into_response()
}

/// `GET /api/v1/sections/{id}/data`: what a personal section shows, as
/// typed JSON, for a reader its audience and its readers admit; `404` for
/// anyone else, as for a section that does not exist.
pub(crate) async fn data(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<String>,
) -> Response {
    // A section the caller does not see is no section to them (ADR 22).
    let Some(section) = state
        .sections
        .get(&id)
        .filter(|section| section.shown_to(caller.principal.as_ref()))
    else {
        return error(StatusCode::NOT_FOUND, "no such section");
    };
    match state
        .service
        .section_data(section, caller.principal.as_ref(), Reader::Person)
        .await
    {
        Ok(data) => Json(data).into_response(),
        Err(refusal) => error(status_of(refusal), &refusal.to_string()),
    }
}

/// The screen of section `id` for `caller`: what it shows first, when it
/// shows a personal capability, then the apps placed in it. `None` for a
/// section that does not exist or that the caller does not see (ADR 22,
/// ADR 25).
pub(crate) async fn section_screen(
    state: &Shared,
    caller: &Caller,
    lang: Lang,
    id: &str,
) -> Option<(StatusCode, Screen)> {
    let section = state
        .sections
        .get(id)
        .filter(|section| section.shown_to(caller.principal.as_ref()))?;
    let texts = state.texts(lang, caller.principal.as_ref());
    let module = section.module.unwrap_or(Module::Apps);
    let title = section.names.get(lang.code()).to_string();
    let failed = |detail: Option<String>| Block::Notice {
        title: String::new(),
        tone: Tone::Failed,
        text: texts.t("apps.section_failed"),
        detail,
        code: None,
    };
    if section.shows.is_none() {
        // A section of apps only: as it was before ADR 25.
        let (status, screen) = match state.service.installed_apps() {
            Some(apps) => match apps.section_screen(id, &texts).await {
                Ok(screen) => (StatusCode::OK, screen),
                Err(paapeos_app::apps::AppError::Refused(refusal))
                    if refusal.kind == paapeos_core::api::apps::AppRefusalKind::NotFound =>
                {
                    return None;
                }
                Err(paapeos_app::apps::AppError::Unavailable(error)) => (
                    StatusCode::SERVICE_UNAVAILABLE,
                    Screen {
                        module,
                        title,
                        blocks: vec![failed(Some(error))],
                    },
                ),
                Err(paapeos_app::apps::AppError::Refused(refusal)) => (
                    StatusCode::SERVICE_UNAVAILABLE,
                    Screen {
                        module,
                        title,
                        blocks: vec![failed(Some(refusal.message))],
                    },
                ),
            },
            None => (
                StatusCode::SERVICE_UNAVAILABLE,
                Screen {
                    module,
                    title,
                    blocks: vec![failed(None)],
                },
            ),
        };
        return Some((status, screen));
    }
    let mut screen = match state.service.section_data_screen(section, &texts).await {
        Ok(screen) => screen,
        Err((refusal, screen)) => return Some((status_of(refusal), screen)),
    };
    if let Some(apps) = state.service.installed_apps().filter(|apps| apps.enabled()) {
        match apps.section_blocks(section, &texts).await {
            Ok(blocks) => screen.blocks.extend(blocks),
            Err(error) => screen.blocks.push(failed(Some(error.to_string()))),
        }
    }
    Some((StatusCode::OK, screen))
}

/// `GET /api/v1/sections/{id}/screen`: a section's screen as blocks,
/// translated (`Accept-Language`); `404` for a section the caller does not
/// see.
pub(crate) async fn screen(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let lang = lang_from(&headers, state.server.default_lang);
    match section_screen(&state, &caller, lang, &id).await {
        Some((status, screen)) => (status, Json(screen)).into_response(),
        None => error(StatusCode::NOT_FOUND, "no such section"),
    }
}
