//! Apps, sections, events and notifications (ADR 13 to 15). Each route
//! asks a use case and turns its answer, or its refusal, into a response:
//! the use cases check roles and grants, decide and audit.
//!
//! A refusal is `{"error", "kind", "message", "field"}` with a status that
//! matches its kind.

use crate::auth::Caller;
use crate::controllers::pool::person;
use crate::{lang_from, render, Shared};
use axum::body::{Body, BodyDataStream, Bytes};
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, StatusCode, Uri};
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use paapeos_app::apps::{AppError, Apps, FileFor};
use paapeos_app::events::{Notifier, StreamsFull, STREAMS_MAX, STREAMS_PER_HOLDER};
use paapeos_app::updates::told_app;
use paapeos_core::access::Subject;
use paapeos_core::api::apps::{
    ActionRequest, AppList, AppRefusal, AppRefusalKind, AppRequestList, InstallRequest, MarkRead,
    Marked, NotificationList, Sections, Subscriptions, UpdateRequest,
};
use paapeos_core::apps::FILE_MEGABYTES_MAX;
use paapeos_core::credentials::ActorKind;
use paapeos_core::events::EventPage;
use paapeos_core::model::Principal;
use paapeos_core::ports::{Pieces, ProviderError, ProviderResult};
use paapeos_core::presentation::ui::{Block, Screen, Tone};
use paapeos_core::service::Capability;
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::json;
use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

type Answer = Result<Response, Response>;

/// The secret an app sent, found by the `identify` middleware: a bearer
/// token that starts with the apps' prefix. Only the routes for apps read
/// it, and the use case decides what it may do.
#[derive(Clone)]
pub(crate) struct AppSecret(pub(crate) String);

/// The HTTP status of a refusal of `kind`.
pub(crate) fn status_of(kind: AppRefusalKind) -> StatusCode {
    match kind {
        AppRefusalKind::Forbidden | AppRefusalKind::NotGranted => StatusCode::FORBIDDEN,
        AppRefusalKind::Off | AppRefusalKind::NotFound => StatusCode::NOT_FOUND,
        AppRefusalKind::Conflict | AppRefusalKind::Disabled => StatusCode::CONFLICT,
        AppRefusalKind::Unreachable => StatusCode::BAD_GATEWAY,
        AppRefusalKind::TooMany => StatusCode::TOO_MANY_REQUESTS,
        AppRefusalKind::TooLarge => StatusCode::PAYLOAD_TOO_LARGE,
        AppRefusalKind::NotAccepted => StatusCode::UNSUPPORTED_MEDIA_TYPE,
        _ => StatusCode::BAD_REQUEST,
    }
}

fn refusal(refusal: AppRefusal) -> Response {
    let mut body = serde_json::to_value(&refusal).unwrap_or_default();
    body["error"] = json!(refusal.message);
    (status_of(refusal.kind), Json(body)).into_response()
}

fn failure(error: AppError) -> Response {
    match error {
        AppError::Refused(refused) => refusal(refused),
        AppError::Unavailable(message) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": message })),
        )
            .into_response(),
    }
}

fn off(what: &str) -> Response {
    refusal(AppRefusal::new(
        AppRefusalKind::Off,
        format!("{what} are off on this server"),
    ))
}

fn apps(state: &Shared) -> Result<&Apps, Response> {
    state
        .service
        .installed_apps()
        .map(|apps| &**apps)
        .ok_or_else(|| off("apps"))
}

/// The installed apps, for `caller` to change them (ADR 49).
fn changed_by(state: &Shared, caller: &Caller) -> Result<Arc<Apps>, Response> {
    state
        .service
        .apps_changed_by(&caller.asker())
        .ok_or_else(|| off("apps"))
}

fn notifier(state: &Shared) -> Result<&Notifier, Response> {
    state
        .service
        .notifier()
        .map(|notifier| &**notifier)
        .ok_or_else(|| off("events and notifications"))
}

fn body<T: DeserializeOwned>(bytes: &Bytes) -> Result<T, Response> {
    let bytes: &[u8] = if bytes.is_empty() { b"{}" } else { bytes };
    // Strict: a key the body's types do not know is refused, even inside
    // the types a client reads leniently.
    paapeos_core::strict::json(bytes).map_err(|error| {
        refusal(AppRefusal::new(
            AppRefusalKind::Invalid,
            format!("the body is not what this route takes: {error}"),
        ))
    })
}

fn ok<T: serde::Serialize>(value: T) -> Response {
    Json(value).into_response()
}

// ---------------------------------------------------------------- sections

/// `GET /api/v1/sections`: the sections the caller sees (ADR 22); a
/// personal one (ADR 25) only for the readers it admits.
pub(crate) async fn sections(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
) -> Json<Sections> {
    Json(Sections {
        sections: state
            .sections
            .shown_to(caller.principal.as_ref())
            .into_iter()
            .filter(|section| crate::controllers::personal::seen_by(section, &caller))
            .collect(),
    })
}

/// `GET /api/v1/sections/{id}/apps`: the apps of a section, as blocks.
pub(crate) async fn section_apps(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Answer {
    // A personal section's readers (ADR 25) narrow who sees its apps too:
    // to anyone else it is no section (ADR 22).
    let Some(section) = state
        .sections
        .get(&id)
        .filter(|section| crate::controllers::personal::seen_by(section, &caller))
    else {
        return Err(refusal(AppRefusal::new(
            AppRefusalKind::NotFound,
            "no such section",
        )));
    };
    let lang = lang_from(&headers, state.server.default_lang);
    let asker = caller.asker();
    let texts = state.texts_as(lang, &asker);
    if id == paapeos_core::studio::SECTION {
        return Ok(ok(studio_section(&state, &caller, &texts, &id).await));
    }
    let apps = apps(&state)?;
    let lead = state.service.section_lead(&id, &texts).await;
    apps.section_screen_led(section, &texts, lead)
        .await
        .map(ok)
        .map_err(failure)
}

/// The declared section `studio` (ADR 29): the Studio first, then the apps
/// placed in it, when apps are on.
pub(crate) async fn studio_section(
    state: &Shared,
    caller: &Caller,
    texts: &paapeos_app::screens::Texts<'_>,
    id: &str,
) -> Screen {
    let mut screen = state.service.studio_screen(texts, &caller.asker()).await;
    if let Some(section) = state.sections.get(id) {
        screen.title = section.names.get(texts.lang.code()).to_string();
    }
    if let Some(apps) = state.service.installed_apps() {
        if let Ok(placed) = apps.section_screen(id, texts).await {
            screen
                .blocks
                .extend(placed.blocks.into_iter().filter(|block| {
                    !matches!(
                        block,
                        Block::Notice {
                            tone: Tone::Empty,
                            ..
                        }
                    )
                }));
        }
    }
    screen
}

/// `GET /sections/{id}`: the page of a section: what it shows first, when
/// it shows personal data its audience lets the caller see, then its apps.
pub(crate) async fn section_page(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    uri: Uri,
    Path(id): Path<String>,
) -> Response {
    // A section the caller is not in the audience of is no section to them
    // (ADR 22).
    let shown = state
        .sections
        .get(&id)
        .filter(|section| crate::controllers::personal::seen_by(section, &caller));
    let module = shown.and_then(|section| section.module);
    let cx = state.ctx(&headers, &caller, module);
    // A section the caller does not see is `None` here too.
    let Some((status, screen)) =
        crate::controllers::personal::section_screen(&state, &caller, cx.lang, &id).await
    else {
        return crate::controllers::pages::not_found(
            State(state.clone()),
            Some(Extension(caller)),
            headers,
            uri,
        )
        .await;
    };
    let mut response = crate::page(render::screen(&cx, &screen));
    *response.status_mut() = status;
    response
}

// -------------------------------------------------------------------- apps

/// `GET /api/v1/apps/installed`.
pub(crate) async fn list(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
) -> Answer {
    let Some(apps) = state.service.installed_apps() else {
        return Ok(ok(AppList {
            enabled: false,
            apps: Vec::new(),
        }));
    };
    let list = apps
        .list(caller.principal.as_ref())
        .await
        .map_err(failure)?;
    Ok(ok(AppList {
        enabled: apps.enabled(),
        apps: list,
    }))
}

/// `GET /api/v1/apps/installed/{id}`.
pub(crate) async fn detail(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<String>,
) -> Answer {
    apps(&state)?
        .detail(&id, caller.principal.as_ref())
        .await
        .map(ok)
        .map_err(failure)
}

/// `POST /api/v1/apps/installed`.
pub(crate) async fn install(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    bytes: Bytes,
) -> Answer {
    let actor = person(&caller, &headers)?;
    let request: InstallRequest = body(&bytes)?;
    let installed = changed_by(&state, &caller)?
        .install(&actor, request)
        .await
        .map_err(failure)?;
    Ok((StatusCode::CREATED, Json(installed)).into_response())
}

/// `PUT /api/v1/apps/installed/{id}`.
pub(crate) async fn update(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(id): Path<String>,
    bytes: Bytes,
) -> Answer {
    let actor = person(&caller, &headers)?;
    let request: UpdateRequest = body(&bytes)?;
    changed_by(&state, &caller)?
        .update(&actor, &id, request)
        .await
        .map(|app| ok(told_app(app, actor.role.may_act())))
        .map_err(failure)
}

/// `DELETE /api/v1/apps/installed/{id}`.
pub(crate) async fn remove(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Answer {
    let actor = person(&caller, &headers)?;
    changed_by(&state, &caller)?
        .remove(&actor, &id)
        .await
        .map_err(failure)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

async fn set_enabled(
    state: &Shared,
    caller: &Caller,
    headers: &HeaderMap,
    id: &str,
    enabled: bool,
) -> Answer {
    let actor = person(caller, headers)?;
    changed_by(state, caller)?
        .set_enabled(&actor, id, enabled)
        .await
        .map(|app| ok(told_app(app, actor.role.may_act())))
        .map_err(failure)
}

/// `POST /api/v1/apps/installed/{id}/enable`.
pub(crate) async fn enable(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Answer {
    set_enabled(&state, &caller, &headers, &id, true).await
}

/// `POST /api/v1/apps/installed/{id}/disable`.
pub(crate) async fn disable(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Answer {
    set_enabled(&state, &caller, &headers, &id, false).await
}

/// Which thing of a list a screen of an app is about.
#[derive(Deserialize)]
pub(crate) struct ItemQuery {
    #[serde(default)]
    pub(crate) item: Option<String>,
}

/// `GET /api/v1/apps/installed/{id}/screens/{widget}?item=`.
pub(crate) async fn screen(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path((id, widget)): Path<(String, String)>,
    Query(query): Query<ItemQuery>,
) -> Answer {
    let lang = lang_from(&headers, state.server.default_lang);
    let asker = caller.asker();
    let texts = state.texts_as(lang, &asker);
    apps(&state)?
        .screen(&id, &widget, query.item.as_deref(), &texts)
        .await
        .map(ok)
        .map_err(failure)
}

/// The longest the rest of a refused file is read, to be dropped.
const REST_TIME: Duration = Duration::from_secs(10);

/// What a device sends, a piece at a time.
pub(crate) struct Sending(pub(crate) BodyDataStream);

#[paapeos_core::async_trait]
impl Pieces for Sending {
    async fn next(&mut self) -> ProviderResult<Option<Vec<u8>>> {
        let piece = futures::StreamExt::next(&mut self.0).await.transpose();
        piece
            .map(|piece| piece.map(|piece| piece.to_vec()))
            .map_err(|_| ProviderError::Unreachable("the file ended early".into()))
    }
}

impl Sending {
    /// Reads what a device still sends of a refused file and drops it, within
    /// the size of the largest file and [`REST_TIME`]: a device that is cut
    /// while it sends seldom reads the answer, which says what is wrong.
    pub(crate) async fn read_off(mut self) {
        let mut left = u64::from(FILE_MEGABYTES_MAX) * 1024 * 1024;
        let reading = async {
            while let Ok(Some(piece)) = self.next().await {
                match left.checked_sub(piece.len() as u64) {
                    Some(rest) => left = rest,
                    None => return,
                }
            }
        };
        // Past its time the connection closes with the rest unread.
        let _ = tokio::time::timeout(REST_TIME, reading).await;
    }
}

/// `?action=&field=` of a file: the field of a form it is for.
#[derive(Deserialize)]
pub(crate) struct FileQuery {
    #[serde(default)]
    action: String,
    #[serde(default)]
    field: String,
}

/// `PUT /api/v1/files/sent?action=&field=`: a file on its way to an app, as
/// the raw body, for one field of a form of one of its actions. It answers
/// the app's handle for it, which the form is then sent with. Nothing of it
/// stays here (ADR 87).
pub(crate) async fn send_file(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Query(query): Query<FileQuery>,
    body: Body,
) -> Answer {
    person(&caller, &headers)?;
    let length = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|length| length.to_str().ok())
        .and_then(|length| length.parse().ok());
    let Some(to) = FileFor::field(&query.action, &query.field) else {
        return Err(refusal(AppRefusal::new(
            AppRefusalKind::NotFound,
            "no form of an app has such a field",
        )));
    };
    let lang = lang_from(&headers, state.server.default_lang);
    let asker = caller.asker();
    let texts = state.texts_as(lang, &asker);
    let apps = apps(&state)?;
    let mut sending = Sending(body.into_data_stream());
    match apps.send_file(to, length, &mut sending, &texts).await {
        Ok(file) => Ok(ok(json!({ "file": file }))),
        Err(error) => {
            sending.read_off().await;
            Err(failure(error))
        }
    }
}

/// `GET /api/v1/apps/installed/{id}/pictures/{picture}`: a picture an app
/// shows, asked of it for who looks. No cache keeps it, no other site shows
/// it, and nothing in it runs: its type is what its bytes say.
pub(crate) async fn picture(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path((id, picture)): Path<(String, String)>,
) -> Answer {
    let lang = lang_from(&headers, state.server.default_lang);
    let asker = caller.asker();
    let texts = state.texts_as(lang, &asker);
    let found = apps(&state)?
        .picture(&id, &picture, &texts)
        .await
        .map_err(failure)?;
    let mut response = found.bytes.into_response();
    for (name, value) in [
        (header::CONTENT_TYPE, found.content_type),
        (header::CACHE_CONTROL, "no-store"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (
            header::CONTENT_SECURITY_POLICY,
            "default-src 'none'; sandbox",
        ),
        (
            HeaderName::from_static("cross-origin-resource-policy"),
            "same-origin",
        ),
    ] {
        response
            .headers_mut()
            .insert(name, HeaderValue::from_static(value));
    }
    Ok(response)
}

/// `POST /api/v1/apps/installed/{id}/actions/{action}`.
pub(crate) async fn action(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path((id, action)): Path<(String, String)>,
    bytes: Bytes,
) -> Answer {
    let actor = person(&caller, &headers)?;
    let request: ActionRequest = body(&bytes)?;
    let lang = lang_from(&headers, state.server.default_lang);
    apps(&state)?
        .run_action(
            &caller.asker(),
            &actor,
            &id,
            &action,
            request.params,
            lang.code(),
        )
        .await
        .map(ok)
        .map_err(failure)
}

#[derive(Deserialize)]
pub(crate) struct SearchQuery {
    #[serde(default)]
    q: String,
}

/// `GET /api/v1/apps/search?q=`.
pub(crate) async fn search(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Query(query): Query<SearchQuery>,
) -> Answer {
    let lang = lang_from(&headers, state.server.default_lang);
    let asker = caller.asker();
    let texts = state.texts_as(lang, &asker);
    apps(&state)?
        .search(&query.q, &texts)
        .await
        .map(ok)
        .map_err(failure)
}

/// `GET /api/v1/apps/self/capabilities/{capability}`: an app reads back a
/// capability it was granted, with its own secret.
pub(crate) async fn read_capability(
    State(state): State<Shared>,
    secret: Option<Extension<AppSecret>>,
    Path(capability): Path<String>,
) -> Answer {
    let Some(Extension(AppSecret(secret))) = secret else {
        return Err(refusal(AppRefusal::new(
            AppRefusalKind::Forbidden,
            "send the app's secret as Authorization: Bearer",
        )));
    };
    let capability: Capability = serde_json::from_value(json!(capability))
        .ok()
        .filter(|capability| *capability != Capability::Unknown)
        .ok_or_else(|| {
            refusal(AppRefusal::new(
                AppRefusalKind::NotFound,
                "this build has no such capability",
            ))
        })?;
    state
        .service
        .read_for_app(&secret, capability)
        .await
        .map(ok)
        .map_err(failure)
}

// ------------------------------------------------------------------ events

#[derive(Deserialize)]
pub(crate) struct EventsQuery {
    #[serde(default)]
    after: Option<u64>,
    #[serde(default)]
    limit: Option<usize>,
}

/// Who reads events, for the rules (ADR 49): nobody, when it is not said.
fn reader(caller: &Caller) -> Subject<'_> {
    caller.subject().unwrap_or_else(Subject::nobody)
}

/// `GET /api/v1/events?after=&limit=`: a page of the event log, without what
/// the caller may not be told of.
pub(crate) async fn events(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    Query(query): Query<EventsQuery>,
) -> Answer {
    let notifier = notifier(&state)?;
    let after = query.after.unwrap_or(0);
    notifier
        .read(&reader(&caller), after, query.limit.unwrap_or(100))
        .await
        .map(ok)
        .map_err(|error| failure(AppError::Unavailable(error.to_string())))
}

/// How long one event stream lasts before the client must ask again.
const STREAM_LIFETIME: Duration = Duration::from_secs(600);

/// What proved who opened a stream, to ask again while it lasts.
enum Credential {
    /// Nothing: open mode, where anyone reads.
    Nobody,
    /// A token of `[[auth.tokens]]`.
    Token(String),
    /// A session, a browser's or a program's, by its id: asked again by id
    /// alone, since presenting its secret again could retire it.
    Session(String),
}

impl Credential {
    fn of(caller: &Caller, headers: &HeaderMap) -> Credential {
        if let Some(id) = &caller.session {
            return Credential::Session(id.clone());
        }
        match caller.via {
            crate::auth::Via::Token => {
                crate::bearer_token(headers).map_or(Credential::Nobody, Credential::Token)
            }
            crate::auth::Via::Session | crate::auth::Via::Nothing => Credential::Nobody,
        }
    }

    /// Whether it still lets its holder read.
    async fn still_valid(&self, state: &Shared) -> bool {
        match self {
            Credential::Nobody => state.auth.mode() == crate::auth::AuthMode::Open,
            Credential::Token(token) => state.auth.verify(token).is_some(),
            Credential::Session(id) => {
                state
                    .auth
                    .session_live(id, paapeos_core::model::time::now_unix())
                    .await
            }
        }
    }
}

fn sse_events(page: &EventPage) -> Vec<Result<SseEvent, Infallible>> {
    let mut out = Vec::new();
    if page.missed > 0 {
        out.push(Ok(SseEvent::default()
            .event("missed")
            .data(json!({ "missed": page.missed }).to_string())));
    }
    for event in &page.events {
        out.push(Ok(SseEvent::default()
            .id(event.seq.to_string())
            .event(event.kind.slug())
            .data(serde_json::to_string(event).unwrap_or_default())));
    }
    out
}

/// `GET /api/v1/events/stream`: the events as they are published, as
/// server-sent events. It starts after `Last-Event-ID`, or `?after=`, or
/// at the newest event; a client that comes back with its last id misses
/// nothing the log still keeps, and is told with a `missed` event what the
/// retention dropped.
pub(crate) async fn stream(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Query(query): Query<EventsQuery>,
) -> Answer {
    let bus = notifier(&state)?.bus().clone();
    let readers = notifier(&state)?.readers().clone();
    let credential = Credential::of(&caller, &headers);
    // Callers are counted by name; everyone without one (open mode)
    // shares one name, so they cannot take what signed-in callers need.
    let who = caller.principal.as_ref().map_or_else(
        || "(anonymous)".to_string(),
        |principal| principal.name.clone(),
    );
    let slot = match bus.stream_place(&who) {
        Ok(slot) => slot,
        Err(StreamsFull::Holder) => {
            return Err(refusal(AppRefusal::new(
                AppRefusalKind::TooMany,
                format!("at most {STREAMS_PER_HOLDER} event streams per caller are open at once"),
            )))
        }
        Err(StreamsFull::Bus) => {
            return Err(refusal(AppRefusal::new(
                AppRefusalKind::TooMany,
                format!("at most {STREAMS_MAX} event streams are open at once"),
            )))
        }
    };
    let after = headers
        .get("last-event-id")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse().ok())
        .or(query.after)
        .unwrap_or_else(|| bus.last());
    let subscription = bus.subscribe(after);
    let until = tokio::time::Instant::now() + STREAM_LIFETIME;
    let stream = futures::stream::unfold(
        (subscription, slot, state, credential, readers, caller),
        move |(mut subscription, slot, state, credential, readers, caller)| async move {
            loop {
                // A stream ends at its lifetime, and before sending anything
                // once its caller is no longer signed in; the client comes
                // back with its Last-Event-ID and is asked again.
                let next = tokio::time::timeout_at(until, subscription.next(50)).await;
                let Ok(next) = next else { return None };
                if !credential.still_valid(&state).await {
                    return None;
                }
                match next {
                    None => return None,
                    Some(Ok(mut page)) => {
                        // By the rules of now, not of when it was opened. If
                        // they cannot be asked, the client comes back with
                        // the last event it was sent.
                        page.events = readers.shown(&reader(&caller), page.events).await.ok()?;
                        let events = sse_events(&page);
                        return Some((
                            futures::stream::iter(events),
                            (subscription, slot, state, credential, readers, caller),
                        ));
                    }
                    // The log could not be read: try again shortly; the
                    // cursor did not move, so nothing is skipped.
                    Some(Err(_)) => tokio::time::sleep(Duration::from_secs(1)).await,
                }
            }
        },
    );
    use futures::StreamExt;
    Ok(Sse::new(stream.flatten())
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
        .into_response())
}

/// `GET /api/v1/apps/requests`: the installed apps' requests that wait for
/// the caller. Only a person reads them; a program's credential gets none.
pub(crate) async fn requests(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Answer {
    if caller.kind != Some(ActorKind::Person) || !caller.is_person() {
        return Err(refusal(AppRefusal::new(
            AppRefusalKind::Forbidden,
            "only a person reads the requests of installed apps",
        )));
    }
    let lang = lang_from(&headers, state.server.default_lang);
    let asker = caller.asker();
    let texts = state.texts_as(lang, &asker);
    let Some(apps) = state.service.installed_apps() else {
        return Ok(ok(AppRequestList::default()));
    };
    apps.requests(&texts).await.map(ok).map_err(failure)
}

// ----------------------------------------------------------- notifications

fn principal(caller: &Caller, headers: &HeaderMap) -> Result<Principal, Response> {
    person(caller, headers)
}

#[derive(Deserialize)]
pub(crate) struct NotificationsQuery {
    #[serde(default)]
    unread: bool,
    #[serde(default)]
    limit: Option<usize>,
}

/// `GET /api/v1/notifications`: the caller's own.
pub(crate) async fn notifications(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Query(query): Query<NotificationsQuery>,
) -> Answer {
    let who = principal(&caller, &headers)?;
    let owner = paapeos_core::roster::state_key(&who.name, caller.generation);
    let now = paapeos_core::model::time::now_unix();
    let waiting = state.auth.waiting_for(Some(&who)).await;
    let (mut notifications, unread) = notifier(&state)?
        .list_for(
            &reader(&caller),
            &owner,
            query.unread,
            query.limit.unwrap_or(50),
            &waiting,
            now,
        )
        .await
        .map_err(|error| failure(AppError::Unavailable(error.to_string())))?;
    paapeos_app::device_notices::tell(
        &mut notifications,
        &waiting,
        now,
        &state.i18n,
        crate::lang_from(&headers, state.server.default_lang),
    );
    Ok(ok(NotificationList {
        notifications,
        unread,
    }))
}

/// `POST /api/v1/notifications/read`.
pub(crate) async fn mark_read(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    bytes: Bytes,
) -> Answer {
    let who = principal(&caller, &headers)?;
    let owner = paapeos_core::roster::state_key(&who.name, caller.generation);
    let request: MarkRead = body(&bytes)?;
    let marked = notifier(&state)?
        .mark_read(&owner, request.id)
        .await
        .map_err(|error| failure(AppError::Unavailable(error.to_string())))?;
    Ok(ok(Marked { marked }))
}

/// `GET /api/v1/notifications/subscriptions`.
pub(crate) async fn subscriptions(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Answer {
    let who = principal(&caller, &headers)?;
    let owner = paapeos_core::roster::state_key(&who.name, caller.generation);
    let topics = notifier(&state)?
        .subscriptions(&owner)
        .await
        .map_err(|error| failure(AppError::Unavailable(error.to_string())))?;
    Ok(ok(Subscriptions { topics }))
}

/// `PUT /api/v1/notifications/subscriptions`.
pub(crate) async fn subscribe(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    bytes: Bytes,
) -> Answer {
    use paapeos_app::events::SubscriptionError;
    principal(&caller, &headers)?;
    let request: Subscriptions = body(&bytes)?;
    notifier(&state)?;
    let topics = state
        .service
        .subscribe(&caller.asker(), &reader(&caller), request.topics)
        .await
        .map_err(|error| match error {
            SubscriptionError::Invalid(message) => {
                refusal(AppRefusal::new(AppRefusalKind::Invalid, message))
            }
            SubscriptionError::NotTheirs(_) => refusal(AppRefusal::new(
                AppRefusalKind::Forbidden,
                error.to_string(),
            )),
            SubscriptionError::Unavailable(message) => failure(AppError::Unavailable(message)),
        })?;
    Ok(ok(Subscriptions { topics }))
}
