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
use paapeos_core::credentials::ActorKind;
use paapeos_core::model::Module;
use paapeos_core::personal::readers::Reader;
use paapeos_core::presentation::i18n::Lang;
use paapeos_core::presentation::ui::{Block, Screen, Tone};
use paapeos_core::sections::SectionDeclaration;
use serde_json::json;

/// How `caller` reads: a credential issued for an agent (ADR 22) reads as
/// one on every route, not only through MCP.
pub(crate) fn reader_of(caller: &Caller) -> Reader {
    if caller.kind == Some(ActorKind::Agent) {
        Reader::Agent
    } else {
        Reader::Person
    }
}

/// Whether `caller` sees `section`: its audience and its readers admit them
/// as what they are, a person or an agent.
pub(crate) fn seen_by(section: &SectionDeclaration, caller: &Caller) -> bool {
    section.admits(caller.principal.as_ref(), reader_of(caller))
}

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
        .filter(|section| seen_by(section, &caller))
    else {
        return error(StatusCode::NOT_FOUND, "no such section");
    };
    match state
        .service
        .section_data(section, caller.principal.as_ref(), reader_of(&caller))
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
        .filter(|section| seen_by(section, caller))?;
    let asker = caller.asker();
    let texts = state.texts_as(lang, &asker);
    let module = section.module.unwrap_or(Module::Apps);
    let title = section.names.get(lang.code()).to_string();
    if id == paapeos_core::studio::SECTION && section.shows.is_none() {
        let screen = crate::controllers::apps::studio_section(state, caller, &texts, id).await;
        return Some((StatusCode::OK, screen));
    }
    // What a section of the system shows of its own (ADR 26), such as the
    // smart home in a section `home`.
    let lead = state.service.section_lead(id, &texts).await;
    let failed = |detail: Option<String>| Block::Notice {
        title: String::new(),
        tone: Tone::Failed,
        text: texts.t("apps.section_failed"),
        detail,
        code: None,
    };
    if section.shows.is_none() {
        let failing = |detail: Option<String>| {
            let mut blocks = lead.clone();
            blocks.push(failed(detail));
            Screen {
                module,
                title: title.clone(),
                blocks,
            }
        };
        let (status, screen) = match state.service.installed_apps() {
            Some(apps) => match apps.section_screen_led(section, &texts, lead.clone()).await {
                Ok(screen) => (StatusCode::OK, screen),
                Err(paapeos_app::apps::AppError::Refused(refusal))
                    if refusal.kind == paapeos_core::api::apps::AppRefusalKind::NotFound =>
                {
                    return None;
                }
                Err(paapeos_app::apps::AppError::Unavailable(error)) => {
                    (StatusCode::SERVICE_UNAVAILABLE, failing(Some(error)))
                }
                Err(paapeos_app::apps::AppError::Refused(refusal)) => (
                    StatusCode::SERVICE_UNAVAILABLE,
                    failing(Some(refusal.message)),
                ),
            },
            None => (StatusCode::SERVICE_UNAVAILABLE, failing(None)),
        };
        return Some((status, screen));
    }
    let mut screen = match state.service.section_data_screen(section, &texts).await {
        Ok(screen) => screen,
        Err((refusal, screen)) => return Some((status_of(refusal), screen)),
    };
    screen.blocks.extend(lead.clone());
    if let Some(apps) = state.service.installed_apps().filter(|apps| apps.enabled()) {
        match apps.section_blocks(section, &texts).await {
            Ok(blocks) => {
                // An app that keeps this data by itself: nobody is told to
                // configure a service for it.
                let given = |shows| {
                    let mut services = state.service.registry().iter();
                    services.any(|service| service.capabilities.contains(&shows))
                };
                if !blocks.is_empty() && !section.shows.is_some_and(given) {
                    screen.blocks.clone_from(&lead);
                }
                screen.blocks.extend(blocks);
            }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::AuthMode;
    use paapeos_core::model::{Principal, Role};

    #[test]
    fn an_agents_own_credential_reads_as_an_agent_on_every_route() {
        let section = |readers: &str| -> SectionDeclaration {
            toml::from_str(&format!(
                "id = \"money\"\nicon = \"wallet\"\norder = 35\nnames = {{ en = \"M\", es = \"M\", pt = \"M\" }}\nshows = \"finance\"\n[readers]\nroles = [\"viewer\"]\n{readers}"
            ))
            .unwrap()
        };
        let mut caller = Caller::nobody(AuthMode::Token);
        caller.principal = Some(Principal {
            name: "helper".into(),
            role: Role::Viewer,
        });
        assert!(seen_by(&section(""), &caller));
        caller.kind = Some(ActorKind::Agent);
        assert!(!seen_by(&section(""), &caller));
        assert!(seen_by(&section("agents = true\n"), &caller));
    }
}
