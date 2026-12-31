//! A router that serves the app protocol for a type that implements
//! [`App`], and [`run`] to serve it.

use crate::bytes::{FileAnswer, FileSent};
use crate::protocol::{
    paths, ActionAnswer, ActionRequest, AppError, Caller, EventsAnswer, ScreenAnswer, SearchAnswer,
};
use crate::secret::Secret;
use axum::body::{Body, Bytes};
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use paapeos_core::apps::{is_own_id, Manifest, Version, HANDLE_MAX, OPTION_MAX};
use paapeos_core::files::{sent_kind, DOWNLOAD_TYPE};
use serde::Deserialize;
use serde_json::json;
use std::collections::VecDeque;
use std::future::Future;
use std::sync::{Arc, Mutex};

/// What an app does. Only [`manifest`](App::manifest) is required; every
/// other method answers "nothing" by default, so an app implements what its
/// manifest declares.
///
/// The router has checked the secret before calling any method but
/// `manifest` and `healthy`.
pub trait App: Send + Sync + 'static {
    /// The manifest, served as JSON at `/.well-known/paapeos/manifest`.
    fn manifest(&self) -> &Manifest;

    /// A screen, by the `screen` a widget declares.
    ///
    /// # Errors
    ///
    /// [`AppError::NotFound`] for a screen the app does not have (the
    /// default); [`AppError::Failed`] when it cannot be built.
    fn screen(
        &self,
        caller: &Caller,
        screen: &str,
    ) -> impl Future<Output = Result<ScreenAnswer, AppError>> + Send {
        let _ = (caller, screen);
        async { Err(AppError::NotFound) }
    }

    /// A screen about one thing of a list, by the `item` a row's target named
    /// ([`place_of`](crate::place_of)). By default it is
    /// [`screen`](App::screen), whatever the item: an app with a detail
    /// implements this, and answers a `None` or an unknown item too.
    ///
    /// # Errors
    ///
    /// As [`screen`](App::screen).
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_app_sdk::{App, AppError, Caller, Manifest, ScreenAnswer};
    ///
    /// struct Plants(Manifest);
    ///
    /// impl App for Plants {
    ///     fn manifest(&self) -> &Manifest {
    ///         &self.0
    ///     }
    ///
    ///     async fn screen_item(
    ///         &self,
    ///         caller: &Caller,
    ///         screen: &str,
    ///         item: Option<&str>,
    ///     ) -> Result<ScreenAnswer, AppError> {
    ///         match (screen, item) {
    ///             ("one", Some("fern")) => Ok(ScreenAnswer::new(Vec::new())),
    ///             ("one", _) => Err(AppError::NotFound),
    ///             _ => self.screen(caller, screen).await,
    ///         }
    ///     }
    /// }
    /// ```
    fn screen_item(
        &self,
        caller: &Caller,
        screen: &str,
        item: Option<&str>,
    ) -> impl Future<Output = Result<ScreenAnswer, AppError>> + Send {
        let _ = item;
        self.screen(caller, screen)
    }

    /// Carries out an action the core already checked and audited. A
    /// retry carries the same `request_id`; the router answers a retry it
    /// has seen with the first answer, without calling this again.
    ///
    /// # Errors
    ///
    /// [`AppError::NotFound`] for an action the app does not have (the
    /// default). An action that ran and failed is an
    /// [`ActionAnswer::failed`], not an error.
    fn action(
        &self,
        caller: &Caller,
        action: &str,
        request: ActionRequest,
    ) -> impl Future<Output = Result<ActionAnswer, AppError>> + Send {
        let _ = (caller, action, request);
        async { Err(AppError::NotFound) }
    }

    /// Keeps a file a person sent for a parameter of an action, and answers
    /// the app's own name for it. The router refuses one for a parameter the
    /// manifest does not declare as a `photo` or a `file`, and one larger
    /// than it says, before this is called.
    ///
    /// # Errors
    ///
    /// [`AppError::NotFound`] when the app takes none (the default);
    /// [`AppError::Failed`] when it cannot be kept.
    fn file(
        &self,
        caller: &Caller,
        file: FileSent,
    ) -> impl Future<Output = Result<String, AppError>> + Send {
        let _ = (caller, file);
        async { Err(AppError::NotFound) }
    }

    /// The bytes of the picture `id` that a card of the app names, as JPEG,
    /// PNG or WebP of at most 2 MiB. The caller is who looks at it: answer
    /// [`AppError::NotFound`] for one that is not theirs.
    ///
    /// # Errors
    ///
    /// [`AppError::NotFound`] for a picture the app does not have (the
    /// default); [`AppError::Failed`] when it cannot be read.
    fn picture(
        &self,
        caller: &Caller,
        id: &str,
    ) -> impl Future<Output = Result<Vec<u8>, AppError>> + Send {
        let _ = (caller, id);
        async { Err(AppError::NotFound) }
    }

    /// The events after the cursor `after` (empty the first time). An
    /// [`EventLog`](crate::EventLog) answers this with
    /// [`page`](crate::EventLog::page).
    ///
    /// # Errors
    ///
    /// [`AppError::Failed`] when they cannot be read. By default there are
    /// none, and the cursor stays.
    fn events(
        &self,
        caller: &Caller,
        after: &str,
    ) -> impl Future<Output = Result<EventsAnswer, AppError>> + Send {
        let _ = caller;
        let next = after.to_string();
        async move {
            Ok(EventsAnswer {
                events: Vec::new(),
                next,
            })
        }
    }

    /// Results for `query`, at most `limit`.
    ///
    /// # Errors
    ///
    /// [`AppError::Failed`] when the app cannot search. By default there
    /// are no results.
    fn search(
        &self,
        caller: &Caller,
        query: &str,
        limit: u32,
    ) -> impl Future<Output = Result<SearchAnswer, AppError>> + Send {
        let _ = (caller, query, limit);
        async {
            Ok(SearchAnswer {
                results: Vec::new(),
            })
        }
    }

    /// Whether the app is up, for its `[health]` path. Up by default.
    fn healthy(&self) -> impl Future<Output = bool> + Send {
        async { true }
    }
}

/// How many answers to actions are remembered, so that a retry is
/// answered without carrying the action out again.
const REMEMBERED: usize = 1024;

struct Shared<A> {
    app: Arc<A>,
    secret: Secret,
    answered: Mutex<VecDeque<(String, ActionAnswer)>>,
}

/// Serves the app protocol for `app`: the manifest without the secret,
/// its `[health]` path (when the manifest has one) without the secret, and
/// every other route only with `secret`.
///
/// # Panics
///
/// When the manifest's health path is one of the protocol's own paths.
pub fn router<A: App>(app: Arc<A>, secret: Secret) -> Router {
    let health = app
        .manifest()
        .health
        .as_ref()
        .and_then(|check| check.path.clone());
    let shared = Arc::new(Shared {
        app,
        secret,
        answered: Mutex::new(VecDeque::new()),
    });
    let mut router = Router::new()
        .route(paths::MANIFEST, get(manifest::<A>))
        .route(paths::SCREEN, get(screen::<A>))
        .route(paths::ACTION, post(action::<A>))
        .route(paths::FILE, post(file::<A>))
        .route(paths::PICTURE, get(picture::<A>))
        .route(paths::EVENTS, get(events::<A>))
        .route(paths::SEARCH, get(search::<A>));
    if let Some(path) = health {
        router = router.route(&path, get(healthy::<A>));
    }
    router
        .fallback(|| async { refusal(StatusCode::NOT_FOUND, "no such route") })
        .with_state(shared)
}

/// Serves `app` at `address` (such as `0.0.0.0:8080`) until it is asked to
/// stop, with Ctrl-C or, as a container or a service is, with SIGTERM. The
/// answers under way end first. It has a runtime of its own, and prints the
/// address it listens at on standard error.
///
/// # Errors
///
/// When the address cannot be bound, or serving fails.
pub fn run<A: App>(app: A, secret: Secret, address: &str) -> std::io::Result<()> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async move {
        let listener = tokio::net::TcpListener::bind(address).await?;
        // Before it says that it serves: whoever reads that may stop it.
        let stopped = asked_to_stop();
        eprintln!(
            "{} listening on http://{}",
            app.manifest().app.id.as_str(),
            listener.local_addr()?
        );
        axum::serve(listener, router(Arc::new(app), secret))
            .with_graceful_shutdown(stopped)
            .await
    })
}

/// Ends on Ctrl-C, and on SIGTERM where there is one.
/// It hears both from when it is called, not only once awaited.
fn asked_to_stop() -> impl std::future::Future<Output = ()> + Send + 'static {
    #[cfg(unix)]
    let terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate());
    async move {
        let interrupt = async {
            let _ = tokio::signal::ctrl_c().await;
        };
        #[cfg(unix)]
        {
            if let Ok(mut terminate) = terminate {
                tokio::select! {
                    () = interrupt => {}
                    _ = terminate.recv() => {}
                }
                return;
            }
        }
        interrupt.await;
    }
}

fn refusal(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "error": message }))).into_response()
}

fn failure(error: &AppError) -> Response {
    let status = match error {
        AppError::NotFound => StatusCode::NOT_FOUND,
        AppError::BadRequest(_) => StatusCode::BAD_REQUEST,
        AppError::Failed(_) => StatusCode::INTERNAL_SERVER_ERROR,
    };
    refusal(status, &error.to_string())
}

/// The caller, when the call carries the secret.
fn admit<A>(shared: &Shared<A>, headers: &HeaderMap) -> Result<Caller, Response> {
    let authorization = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok());
    if !shared.secret.verify(authorization) {
        return Err(refusal(
            StatusCode::UNAUTHORIZED,
            "this call needs the app's secret",
        ));
    }
    Ok(Caller::from_headers(|name| {
        headers.get(name).and_then(|value| value.to_str().ok())
    }))
}

async fn manifest<A: App>(State(shared): State<Arc<Shared<A>>>) -> Response {
    Json(shared.app.manifest()).into_response()
}

async fn healthy<A: App>(State(shared): State<Arc<Shared<A>>>) -> Response {
    if shared.app.healthy().await {
        (StatusCode::OK, "ok").into_response()
    } else {
        (StatusCode::SERVICE_UNAVAILABLE, "down").into_response()
    }
}

#[derive(Deserialize)]
struct Item {
    #[serde(default)]
    item: Option<String>,
}

async fn screen<A: App>(
    State(shared): State<Arc<Shared<A>>>,
    Path(screen): Path<String>,
    Query(query): Query<Item>,
    headers: HeaderMap,
) -> Response {
    let caller = match admit(&shared, &headers) {
        Ok(caller) => caller,
        Err(refused) => return refused,
    };
    let item = query.item.as_deref().and_then(paapeos_core::apps::item);
    match shared.app.screen_item(&caller, &screen, item).await {
        Ok(answer) => Json(answer).into_response(),
        Err(error) => failure(&error),
    }
}

async fn action<A: App>(
    State(shared): State<Arc<Shared<A>>>,
    Path(action): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let caller = match admit(&shared, &headers) {
        Ok(caller) => caller,
        Err(refused) => return refused,
    };
    let request: ActionRequest = match serde_json::from_slice(&body) {
        Ok(request) => request,
        Err(error) => {
            return failure(&AppError::BadRequest(format!(
                "expected {{\"request_id\", \"params\"}}: {error}"
            )))
        }
    };
    let key = format!("{action}\u{0}{}", request.request_id);
    if let Some(answer) = remembered(&shared, &key) {
        return Json(answer).into_response();
    }
    match shared.app.action(&caller, &action, request).await {
        Ok(answer) => {
            remember(&shared, key, answer.clone());
            Json(answer).into_response()
        }
        Err(error) => failure(&error),
    }
}

async fn file<A: App>(
    State(shared): State<Arc<Shared<A>>>,
    Path((action, param)): Path<(String, String)>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let caller = match admit(&shared, &headers) {
        Ok(caller) => caller,
        Err(refused) => return refused,
    };
    let manifest = shared.app.manifest();
    let declared = manifest.action(&action).and_then(|declared| {
        let mut files = declared.params.iter().filter(|param| param.kind.is_file());
        files.find(|declared| declared.name.as_str() == param)
    });
    let Some(most) = declared.map(|declared| declared.max_bytes()) else {
        return refusal(StatusCode::NOT_FOUND, "no action takes such a file");
    };
    let most = usize::try_from(most).unwrap_or(usize::MAX);
    let Ok(bytes) = axum::body::to_bytes(body, most).await else {
        return refusal(
            StatusCode::PAYLOAD_TOO_LARGE,
            "the file is larger than the manifest says, or did not arrive whole",
        );
    };
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or(DOWNLOAD_TYPE);
    let sent = FileSent {
        action,
        param,
        content_type: content_type.to_string(),
        bytes: bytes.into(),
    };
    match shared.app.file(&caller, sent).await {
        Ok(file) if is_own_id(&file, HANDLE_MAX) => Json(FileAnswer { file }).into_response(),
        Ok(_) => failure(&AppError::Failed(format!(
            "the name of a file has 1 to {HANDLE_MAX} letters, digits, _, . and -"
        ))),
        Err(error) => failure(&error),
    }
}

async fn picture<A: App>(
    State(shared): State<Arc<Shared<A>>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let caller = match admit(&shared, &headers) {
        Ok(caller) => caller,
        Err(refused) => return refused,
    };
    if !is_own_id(&id, OPTION_MAX) {
        return failure(&AppError::NotFound);
    }
    match shared.app.picture(&caller, &id).await {
        Ok(bytes) => {
            let kind = sent_kind(&bytes).map_or(DOWNLOAD_TYPE, |(_, kind)| kind);
            ([(header::CONTENT_TYPE, kind)], bytes).into_response()
        }
        Err(error) => failure(&error),
    }
}

fn remembered<A>(shared: &Shared<A>, key: &str) -> Option<ActionAnswer> {
    let answered = shared
        .answered
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    answered
        .iter()
        .find(|(seen, _)| seen == key)
        .map(|(_, answer)| answer.clone())
}

fn remember<A>(shared: &Shared<A>, key: String, answer: ActionAnswer) {
    let mut answered = shared
        .answered
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    answered.push_back((key, answer));
    while answered.len() > REMEMBERED {
        answered.pop_front();
    }
}

/// Whether the server that asks keeps an event for one person to that person:
/// 0.16.0 and those before it publish it.
fn tells_one_person(caller: &Caller) -> bool {
    let version = caller.core_version.as_deref().map(str::parse::<Version>);
    matches!(version, Some(Ok(version)) if (version.major, version.minor) >= (0, 17))
}

#[derive(Deserialize)]
struct After {
    #[serde(default)]
    after: String,
}

async fn events<A: App>(
    State(shared): State<Arc<Shared<A>>>,
    Query(query): Query<After>,
    headers: HeaderMap,
) -> Response {
    let caller = match admit(&shared, &headers) {
        Ok(caller) => caller,
        Err(refused) => return refused,
    };
    match shared.app.events(&caller, &query.after).await {
        Ok(mut answer) => {
            // An older server would publish what is for one person. It is left
            // out, and the cursor still moves past it.
            if !tells_one_person(&caller) {
                answer.events.retain(|event| event.person.is_none());
            }
            Json(answer).into_response()
        }
        Err(error) => failure(&error),
    }
}

#[derive(Deserialize)]
struct Search {
    #[serde(default)]
    q: String,
    #[serde(default)]
    limit: Option<u32>,
}

async fn search<A: App>(
    State(shared): State<Arc<Shared<A>>>,
    Query(query): Query<Search>,
    headers: HeaderMap,
) -> Response {
    let caller = match admit(&shared, &headers) {
        Ok(caller) => caller,
        Err(refused) => return refused,
    };
    let limit = query.limit.unwrap_or(10).clamp(1, 100);
    match shared.app.search(&caller, &query.q, limit).await {
        Ok(mut answer) => {
            answer.results.truncate(limit as usize);
            Json(answer).into_response()
        }
        Err(error) => failure(&error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{Outcome, SearchResult};
    use crate::EventLog;
    use axum::body::Body;
    use axum::http::Request;
    use paapeos_core::presentation::ui::{Block, Tone};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tower::ServiceExt;

    const MANIFEST: &str = r#"
manifest_version = 1
[app]
id = "hello"
version = "0.1.0"
name = "Hello"
section = "apps"
icon = "apps"
levels = ["shortcut", "health", "screen", "actions", "notifications", "search"]
[entry]
kind = "http"
protocol = "paapeos-app/1"
[health]
path = "/healthz"
[[widgets]]
id = "hello"
placement = "section"
title = "Hello"
screen = "hello"
blocks = ["notice"]
[[actions]]
id = "wave"
label = "Wave"
role = "operator"
confirm = "Wave?"
audit = { verb = "hello.wave" }
[[actions.params]]
name = "note"
type = "string"
required = false
[[actions.params]]
name = "picture"
type = "photo"
required = false
max_megabytes = 1
[[events]]
id = "waved"
title = "Someone waved"
severity = "info"
[search]
kinds = ["greeting"]
"#;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

    struct Hello {
        manifest: Manifest,
        waves: AtomicUsize,
        log: EventLog,
    }

    impl App for Hello {
        fn manifest(&self) -> &Manifest {
            &self.manifest
        }

        async fn screen(&self, caller: &Caller, screen: &str) -> Result<ScreenAnswer, AppError> {
            if screen != "hello" {
                return Err(AppError::NotFound);
            }
            Ok(ScreenAnswer::new(vec![Block::Notice {
                title: String::new(),
                tone: Tone::Good,
                text: format!("Hello, {}.", caller.actor.as_deref().unwrap_or("someone")),
                detail: caller.person.clone(),
                code: None,
            }]))
        }

        async fn screen_item(
            &self,
            caller: &Caller,
            screen: &str,
            item: Option<&str>,
        ) -> Result<ScreenAnswer, AppError> {
            let mut answer = self.screen(caller, screen).await?;
            if let (Some(Block::Notice { title, .. }), Some(item)) =
                (answer.blocks.first_mut(), item)
            {
                *title = item.to_string();
            }
            Ok(answer)
        }

        async fn action(
            &self,
            _: &Caller,
            action: &str,
            request: ActionRequest,
        ) -> Result<ActionAnswer, AppError> {
            if action != "wave" {
                return Err(AppError::NotFound);
            }
            let n = self.waves.fetch_add(1, Ordering::SeqCst) + 1;
            self.log
                .push("waved", &request.request_id, "Someone waved.", None);
            Ok(ActionAnswer::succeeded(format!("Wave {n}.")))
        }

        async fn file(&self, caller: &Caller, file: FileSent) -> Result<String, AppError> {
            assert_eq!((&*file.action, &*file.param), ("wave", "picture"));
            assert_eq!(file.content_type, "image/png");
            match caller.person.as_deref() {
                Some("4f1c") => Ok(format!("p-{}", file.bytes.len())),
                _ => Ok("not a name".into()),
            }
        }

        async fn picture(&self, _: &Caller, id: &str) -> Result<Vec<u8>, AppError> {
            match id {
                "p-1" => Ok(PNG.to_vec()),
                _ => Err(AppError::NotFound),
            }
        }

        async fn events(&self, _: &Caller, after: &str) -> Result<EventsAnswer, AppError> {
            Ok(self.log.page(after))
        }

        async fn search(&self, _: &Caller, query: &str, _: u32) -> Result<SearchAnswer, AppError> {
            Ok(SearchAnswer {
                results: (0..5)
                    .map(|n| SearchResult {
                        kind: "greeting".into(),
                        title: format!("{query} {n}"),
                        subtitle: None,
                        url: None,
                        screen: None,
                    })
                    .collect(),
            })
        }
    }

    /// An older paapeOS knows no person in an event, and would publish it.
    #[tokio::test]
    async fn an_older_server_is_not_told_what_is_for_one_person() {
        let (router, hello) = app();
        hello.log.push("waved", "1", "Someone waved.", None);
        let mine = crate::AppEvent::new("waved", "2", "You waved.").for_person("4f1c");
        hello.log.append(mine);
        let asked = async |version: Option<&str>| {
            let mut request =
                Request::get("/paapeos/v1/events?after=").header("authorization", "Bearer s3cret");
            if let Some(version) = version {
                request = request.header(crate::HEADER_VERSION, version);
            }
            let request = request.body(Body::empty()).unwrap();
            let answer = router.clone().oneshot(request).await.unwrap();
            let body = axum::body::to_bytes(answer.into_body(), 10_000).await;
            serde_json::from_slice::<EventsAnswer>(&body.unwrap()).unwrap()
        };
        let whole = asked(Some("0.17.0")).await;
        assert_eq!(whole.events.len(), 2);
        assert_eq!(whole.events[1].person.as_deref(), Some("4f1c"));
        assert_eq!(asked(Some("1.0.0")).await, whole);
        for older in [
            Some("0.16.0"),
            Some("0.16.9"),
            Some("0.15.0"),
            Some("0.9.12"),
            Some("new"),
            None,
        ] {
            let page = asked(older).await;
            assert_eq!(page.events, whole.events[..1], "{older:?}");
            assert_eq!(page.next, whole.next, "the cursor moves past it");
        }
    }

    fn app() -> (Router, Arc<Hello>) {
        let hello = Arc::new(Hello {
            manifest: Manifest::from_toml(MANIFEST).unwrap(),
            waves: AtomicUsize::new(0),
            log: EventLog::default(),
        });
        (router(hello.clone(), Secret::Value("s3cret".into())), hello)
    }

    async fn call(
        router: &Router,
        method: &str,
        uri: &str,
        secret: Option<&str>,
        body: &str,
    ) -> (StatusCode, serde_json::Value) {
        let mut request = Request::builder()
            .method(method)
            .uri(uri)
            .header("x-paapeos-actor", "ana")
            .header("x-paapeos-person", "4f1c");
        if let Some(secret) = secret {
            request = request.header("authorization", format!("Bearer {secret}"));
        }
        let response = router
            .clone()
            .oneshot(request.body(Body::from(body.to_string())).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
        )
    }

    #[tokio::test]
    async fn the_manifest_and_health_need_no_secret_and_the_manifest_reads_back() {
        let (router, _) = app();
        let (status, manifest) = call(&router, "GET", paths::MANIFEST, None, "").await;
        assert_eq!(status, StatusCode::OK);
        let read = Manifest::from_json(manifest.to_string().as_bytes()).unwrap();
        assert_eq!(read, Manifest::from_toml(MANIFEST).unwrap());
        assert_eq!(
            call(&router, "GET", "/healthz", None, "").await.0,
            StatusCode::OK
        );
    }

    #[tokio::test]
    async fn every_other_route_refuses_a_call_without_the_secret() {
        let (router, hello) = app();
        for (method, uri) in [
            ("GET", "/paapeos/v1/screens/hello"),
            ("POST", "/paapeos/v1/actions/wave"),
            ("GET", "/paapeos/v1/events?after="),
            ("GET", "/paapeos/v1/search?q=hi&limit=3"),
            ("POST", "/paapeos/v1/files/wave/picture"),
            ("GET", "/paapeos/v1/pictures/p-1"),
        ] {
            let body = r#"{"request_id":"r-1","params":{}}"#;
            for secret in [None, Some("wrong"), Some("s3cre"), Some("s3cret0")] {
                let (status, _) = call(&router, method, uri, secret, body).await;
                assert_eq!(
                    status,
                    StatusCode::UNAUTHORIZED,
                    "{method} {uri} {secret:?}"
                );
            }
        }
        assert_eq!(hello.waves.load(Ordering::SeqCst), 0, "no action ran");
    }

    #[tokio::test]
    async fn with_the_secret_every_route_answers() {
        let (router, _) = app();
        let secret = Some("s3cret");
        let (status, screen) = call(&router, "GET", "/paapeos/v1/screens/hello", secret, "").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(screen["blocks"][0]["text"], "Hello, ana.");
        assert_eq!(screen["blocks"][0]["detail"], "4f1c", "the person's key");
        for (item, read) in [("a-1", "a-1"), ("a%2Fb", "")] {
            let path = format!("/paapeos/v1/screens/hello?item={item}");
            let (_, about) = call(&router, "GET", &path, secret, "").await;
            assert_eq!(
                about["blocks"][0]["title"], read,
                "one that is none is none"
            );
        }
        let (status, _) = call(&router, "GET", "/paapeos/v1/screens/nope", secret, "").await;
        assert_eq!(status, StatusCode::NOT_FOUND);

        let (_, hits) = call(
            &router,
            "GET",
            "/paapeos/v1/search?q=hi&limit=3",
            secret,
            "",
        )
        .await;
        assert_eq!(hits["results"].as_array().unwrap().len(), 3);
    }

    /// Sends `bytes` as a file for `param` of `wave`, as the core does.
    async fn send(router: &Router, param: &str, bytes: Vec<u8>) -> (StatusCode, String) {
        let request = Request::post(format!("/paapeos/v1/files/wave/{param}"))
            .header("authorization", "Bearer s3cret")
            .header("x-paapeos-person", "4f1c")
            .header("content-type", "image/png")
            .body(Body::from(bytes))
            .unwrap();
        let response = router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let body = axum::body::to_bytes(response.into_body(), 1 << 20).await;
        (status, String::from_utf8(body.unwrap().into()).unwrap())
    }

    #[tokio::test]
    async fn a_file_is_taken_for_a_declared_parameter_and_within_its_size() {
        let (router, _) = app();
        let most = 1024 * 1024;
        let (status, answer) = send(&router, "picture", vec![1; most]).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(answer, format!("{{\"file\":\"p-{most}\"}}"));
        let (status, _) = send(&router, "picture", vec![1; most + 1]).await;
        assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
        for other in ["note", "nothing"] {
            let (status, _) = send(&router, other, vec![1]).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{other}");
        }
    }

    #[tokio::test]
    async fn a_picture_is_served_as_what_it_is() {
        let (router, _) = app();
        let ask = |id: &str| {
            let request = Request::get(format!("/paapeos/v1/pictures/{id}"))
                .header("authorization", "Bearer s3cret")
                .body(Body::empty())
                .unwrap();
            router.clone().oneshot(request)
        };
        let response = ask("p-1").await.unwrap();
        assert_eq!(response.headers()[header::CONTENT_TYPE], "image/png");
        let bytes = axum::body::to_bytes(response.into_body(), 100)
            .await
            .unwrap();
        assert_eq!(bytes, PNG);
        for other in ["p-2", "%2e%2e%2fetc"] {
            let status = ask(other).await.unwrap().status();
            assert_eq!(status, StatusCode::NOT_FOUND, "{other}");
        }
    }

    #[tokio::test]
    async fn an_action_retried_with_the_same_id_runs_once() {
        let (router, hello) = app();
        let body = r#"{"request_id":"r-7","params":{}}"#;
        let (_, first) = call(
            &router,
            "POST",
            "/paapeos/v1/actions/wave",
            Some("s3cret"),
            body,
        )
        .await;
        let (_, again) = call(
            &router,
            "POST",
            "/paapeos/v1/actions/wave",
            Some("s3cret"),
            body,
        )
        .await;
        assert_eq!(first, again);
        assert_eq!(first["outcome"], "succeeded");
        assert_eq!(hello.waves.load(Ordering::SeqCst), 1);
        let answer: ActionAnswer = serde_json::from_value(first).unwrap();
        assert_eq!(answer.outcome, Outcome::Succeeded);

        let (_, events) = call(
            &router,
            "GET",
            "/paapeos/v1/events?after=",
            Some("s3cret"),
            "",
        )
        .await;
        assert_eq!(events["events"].as_array().unwrap().len(), 1);
        let next = events["next"].as_str().unwrap();
        let (_, later) = call(
            &router,
            "GET",
            &format!("/paapeos/v1/events?after={next}"),
            Some("s3cret"),
            "",
        )
        .await;
        assert!(later["events"].as_array().unwrap().is_empty());

        let (status, _) = call(
            &router,
            "POST",
            "/paapeos/v1/actions/wave",
            Some("s3cret"),
            "{",
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
}
