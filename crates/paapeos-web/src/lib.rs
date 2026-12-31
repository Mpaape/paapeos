#![doc = include_str!("../README.md")]

mod access_view;
pub mod auth;
mod context;
mod controllers;
mod diagram;
mod figure_view;
mod gate_view;
mod icons;
pub mod local;
mod mcp;
mod mcp_personal;
mod mcp_studio;
mod media_playback;
mod prefs;
mod qr;
mod reach;
mod reach_view;
mod render;
pub mod routes;
pub mod settings;
mod shell;
pub mod sso;
mod views;

use auth::{Auth, AuthMode, Caller, Via, OLD_SESSION_COOKIE, SESSION_COOKIE};
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::{Json, Router};
use paapeos_app::pool::Pool;
use paapeos_app::screens::Texts;
use paapeos_app::Service;
use paapeos_core::config::Config;
use paapeos_core::credentials::ActorKind;
use paapeos_core::model::{time, Module, Principal, Role};
use paapeos_core::people::OwnGrant;
use paapeos_core::presentation::i18n::{I18n, Lang};
use paapeos_core::sections::SectionCatalog;
use paapeos_core::service::AdapterInfo;
use routes::{Access, Kind};
pub use settings::ServerSettings;
use std::sync::Arc;
use views::Ctx;

pub(crate) const LANG_COOKIE: &str = "paapeos_lang";
/// No inline style and no inline script: the markup carries neither. The
/// only scripts are the service worker and the file that installs it, both
/// served by this server.
pub(crate) const CONTENT_SECURITY_POLICY: &str = "default-src 'self'; script-src 'self'; \
     style-src 'self'; img-src 'self'; object-src 'none'; worker-src 'self'; \
     manifest-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'";

/// Everything the handlers share, built once by the composition root and
/// handed to [`router`].
pub struct AppState {
    /// The use cases. Shared, so the composition root can also sample
    /// health in the background.
    pub service: Arc<Service>,
    /// The kinds of service this build can talk to.
    pub adapters: Vec<AdapterInfo>,
    /// The kernel's part of the configuration.
    pub config: Config,
    /// The `[server]` section.
    pub server: ServerSettings,
    /// API tokens, sessions and the access mode (`[auth]`).
    pub auth: Auth,
    /// The interface texts in every language.
    pub i18n: I18n,
    /// The sections of the navigation, built-in and declared (`[[sections]]`).
    pub sections: SectionCatalog,
    /// The version shown in the footer and served by `/api/v1/version`.
    pub version: &'static str,
}

pub(crate) type Shared = Arc<AppState>;

impl AppState {
    pub(crate) fn ctx<'a>(
        &'a self,
        headers: &HeaderMap,
        caller: &'a Caller,
        active: Option<Module>,
    ) -> Ctx<'a> {
        Ctx {
            lang: lang_from(headers, self.server.default_lang),
            i18n: &self.i18n,
            title: &self.server.title,
            version: self.version,
            refresh_seconds: self.server.refresh_seconds,
            shell: self.server.shell,
            prefs: prefs::Prefs::from_headers(headers),
            // A page drawn for nobody never tells the theme of a person,
            // whoever asked for it (ADR 86).
            look: caller
                .principal
                .as_ref()
                .and_then(|_| views::LOOK.try_with(|look| *look).ok())
                .unwrap_or_else(|| {
                    let nobody = paapeos_core::shell::prefs::Prefs::default();
                    shell::Look::of(&nobody, shell::server_theme(self))
                }),
            active,
            caller,
            sections: &self.sections,
            titles: self.service.has_titles(&caller.asker()),
            requests: self.service.has_requests(&caller.asker()),
            forward_auth: self.config.forward_auth.as_ref(),
            openid: self.auth.openid.as_deref().map(|openid| openid.clients()),
        }
    }

    /// The machine pool, when it is on. Never in open mode: submitting a
    /// task runs a command on a machine, which needs a signed-in operator,
    /// so the composition root refuses that configuration and this answers
    /// `None` should one get here anyway.
    pub(crate) fn pool(&self) -> Option<&Pool> {
        if self.auth.mode() == AuthMode::Open {
            return None;
        }
        self.service.pool().map(|pool| &**pool)
    }

    /// What the kernel needs to write a screen in one language, for one caller.
    pub(crate) fn texts<'a>(&'a self, lang: Lang, caller: Option<&'a Principal>) -> Texts<'a> {
        Texts {
            i18n: &self.i18n,
            lang,
            site: &self.server.title,
            adapters: &self.adapters,
            caller,
            asker: &paapeos_core::people::NOBODY,
        }
    }

    /// As [`texts`](Self::texts), for a screen that may show what belongs
    /// to one person (ADR 31): built for `asker`, whose principal is the
    /// caller.
    pub(crate) fn texts_as<'a>(
        &'a self,
        lang: Lang,
        asker: &'a paapeos_core::people::Asker,
    ) -> Texts<'a> {
        Texts {
            asker,
            ..self.texts(lang, asker.principal())
        }
    }

    /// The document for agents: the owner's rules, then the live state.
    /// The requests that are stuck are told to `who` may follow requests.
    pub(crate) async fn context_document(
        &self,
        who: Option<&Principal>,
        detail: context::Detail,
    ) -> String {
        let mut live = context::Live::default();
        let snapshot = self.service.snapshot().await;
        let following = match who.filter(|_| !snapshot.media.requests.is_empty()) {
            Some(who) => self.service.media_requests_followed(who, None).await.ok(),
            None => None,
        };
        context::modules(&mut live, &snapshot, following.as_ref());
        context::pool(&mut live, self.pool()).await;
        let notes = match &self.config.context.notes_file {
            Some(path) => Some(match tokio::fs::read_to_string(path).await {
                Ok(notes) => notes,
                Err(error) => format!(
                    "The notes file {} could not be read: {error}",
                    path.display()
                ),
            }),
            None => None,
        };
        context::render(
            &self.server.title,
            self.version,
            notes.as_deref(),
            &self.config.inventory,
            detail,
            &live,
        )
    }
}

/// The whole HTTP interface as an axum [`Router`], built from
/// [`routes::catalog`].
///
/// Every route gets the access guard its catalog entry names; every answer
/// gets the security headers (content security policy, `nosniff`,
/// `no-store`, referrer policy); an unknown address gets the 404 page, or
/// JSON under `/api/`.
///
/// # Examples
///
/// ```no_run
/// use paapeos_app::{Providers, Service};
/// use paapeos_core::config::Config;
/// use paapeos_core::presentation::i18n::I18n;
/// use paapeos_web::auth::Auth;
/// use paapeos_web::{router, AppState, ServerSettings};
/// use std::sync::Arc;
/// use std::time::Duration;
///
/// # async fn run() -> Result<(), Box<dyn std::error::Error>> {
/// let state = AppState {
///     service: Arc::new(Service::new(Providers::default(), Vec::new(), Duration::from_secs(3))),
///     adapters: Vec::new(),
///     config: Config::default(),
///     server: ServerSettings::default(),
///     auth: Auth::default(),
///     i18n: I18n::load()?,
///     sections: paapeos_core::sections::SectionCatalog::default(),
///     version: env!("CARGO_PKG_VERSION"),
/// };
/// let listener = tokio::net::TcpListener::bind("127.0.0.1:8080").await?;
/// axum::serve(listener, router(state)).await?;
/// # Ok(())
/// # }
/// ```
pub fn router(state: AppState) -> Router {
    let shared: Shared = Arc::new(state);
    let views = Arc::new(access_view::Views::new(shared.clone()));
    // The caller is known before any route is chosen: what they may reach
    // decides over which service the routes answer (ADR 49).
    let asked_by_a_proxy = controllers::forward_auth::routes(shared.clone());
    let asked_by_applications = controllers::openid::routes(shared.clone());
    let everything_else = Router::new()
        .fallback_service(tower::service_fn(move |request: Request| {
            let views = views.clone();
            async move { Ok::<_, std::convert::Infallible>(views.answer(request).await) }
        }))
        .layer(middleware::from_fn_with_state(shared.clone(), identify))
        .layer(middleware::from_fn(secure_headers))
        .layer(middleware::from_fn_with_state(
            shared,
            answer_what_is_its_own,
        ));
    // Outside those layers (ADR 85): a proxy lets a request through at any
    // `2xx`, and one of them answers `204` to whoever says it is paapeOS;
    // another refuses a bearer token that is an application's own.
    // So do the questions of the programs that sign people in with paapeOS:
    // the secrets they bring are not credentials of the API.
    asked_by_a_proxy
        .merge(asked_by_applications)
        .fallback_service(everything_else)
}

/// Every route of the catalog, each with its guard, over `shared`: for
/// callers `identify` already found.
fn routes_over(shared: Shared) -> Router {
    let mut router: Router<Shared> = Router::new();
    for route in routes::catalog() {
        let (access, kind, members) = (route.access, route.kind, route.members);
        let state = shared.clone();
        let mut handler = (route.handler)().route_layer(middleware::from_fn(
            move |request: Request, next: Next| {
                guard(state.clone(), access, kind, members, request, next)
            },
        ));
        if kind == Kind::Page {
            handler = handler.route_layer(middleware::from_fn_with_state(
                shared.clone(),
                remember_page,
            ));
        }
        if let Some(deprecation) = route.deprecated {
            handler =
                handler.route_layer(middleware::from_fn(move |request: Request, next: Next| {
                    announce_deprecation(deprecation, request, next)
                }));
        }
        router = router.route(route.path, handler);
    }
    router
        .fallback(controllers::pages::not_found)
        .with_state(shared)
}

/// A router whose state is replaced while it serves: settings applied live
/// (ADR 30). Requests already running finish on the state they started
/// with, but for streams of media, which end when the change concerns them
/// (ADR 49).
#[derive(Clone)]
pub struct Live {
    current: Arc<std::sync::RwLock<Router>>,
}

impl Live {
    /// Serves `state` from now on.
    pub fn replace(&self, state: AppState) {
        let (service, config) = (state.service.root(), state.config.clone());
        let auth = state.auth.clone();
        let next = router(state);
        let mut current = self
            .current
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *current = next;
        // Before the new state answers anything: a film it goes on with is
        // already its own, and one it does not is over.
        auth.media_playback.hand_over(&service, &config, &auth);
    }
}

/// [`router`] over `state`, and the handle that replaces it.
pub fn live_router(state: AppState) -> (Router, Live) {
    let live = Live {
        current: Arc::new(std::sync::RwLock::new(router(state))),
    };
    let handle = live.clone();
    let outer = Router::new().fallback_service(tower::service_fn(move |request: Request| {
        let inner = handle
            .current
            .read()
            .map(|current| current.clone())
            .unwrap_or_default();
        async move {
            use tower::ServiceExt;
            inner.oneshot(request).await
        }
    }));
    (outer, live)
}

/// The headers of a deprecated route (ADR 21), on every answer it gives.
async fn announce_deprecation(
    deprecation: routes::Deprecation,
    request: Request,
    next: Next,
) -> Response {
    let mut response = next.run(request).await;
    for (name, value) in deprecation.headers() {
        if let Ok(value) = HeaderValue::from_str(&value) {
            response
                .headers_mut()
                .insert(header::HeaderName::from_static(name), value);
        }
    }
    response
}

/// The header of every answer of this server, which `sw.js` and `pwa.js` read.
const OWN_ANSWER: &str = "x-paapeos";

/// Headers every answer carries, whatever made it: pages, JSON, Markdown,
/// errors. An answer that sets its own cache rule (the stylesheet, icons)
/// keeps it; everything else is never stored.
async fn secure_headers(request: Request, next: Next) -> Response {
    // Not for a page with a form, such as `/device/enrol`: a browser would
    // send the form's `Origin` as `null`, which is refused.
    let referrer = if request.uri().path() == "/pool/phone" {
        "no-referrer"
    } else {
        "same-origin"
    };
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    // Tells the service worker an answer of this server from one a proxy
    // made while it restarts.
    headers.insert(OWN_ANSWER, HeaderValue::from_static("1"));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(header::REFERRER_POLICY, HeaderValue::from_static(referrer));
    headers
        .entry(header::CONTENT_SECURITY_POLICY)
        .or_insert(HeaderValue::from_static(CONTENT_SECURITY_POLICY));
    headers
        .entry(header::CACHE_CONTROL)
        .or_insert(HeaderValue::from_static("no-store"));
    response
}

/// The credentials of an `Authorization: Bearer` header, if the header uses
/// that scheme. The scheme is compared without regard to case (RFC 9110
/// §11.1); any other scheme (`Basic` from a reverse proxy, say) is not ours
/// and gives `None`.
pub(crate) fn bearer_token(headers: &HeaderMap) -> Option<String> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?.trim();
    let (scheme, token) = value.split_once(' ').unwrap_or((value, ""));
    scheme
        .eq_ignore_ascii_case("bearer")
        .then(|| token.trim().to_string())
}

fn identity_generation(
    state: &Shared,
    principal: &Principal,
    kind: Option<ActorKind>,
    grant: Option<&OwnGrant>,
) -> u64 {
    let target = if kind == Some(ActorKind::Person) {
        Some(principal.name.as_str())
    } else {
        grant.map(|grant| grant.person.as_str())
    };
    target
        .and_then(|name| state.auth.roster().generation(name))
        .unwrap_or(0)
}

/// Finds out who is calling: a bearer token, else a session cookie, else
/// nobody. A bearer token is one of `[[auth.tokens]]`, a program's
/// credential from signing in on another device, or, when the pool is on, a
/// machine's credential (the role `machine`, which never has a session). A
/// bearer token that is not valid is refused here, whatever the route, so a
/// client with a wrong token learns it at once. An `Authorization` header
/// with another scheme is ignored. A bearer token with the prefix of an
/// app's secret that is none of these is passed on as one only while the
/// app platform is on, for the routes of apps alone.
///
/// After the answer is made, the session's use is recorded, and when its
/// secret was replaced the new cookie goes with the answer (ADR 12): only on
/// an answer no cache keeps, which then says `no-store`, and never over a
/// cookie the answer sets itself (signing in or out).
async fn identify(State(state): State<Shared>, mut request: Request, next: Next) -> Response {
    // Before anybody is asked who they are: what came in clear goes no
    // further. No layer of its own, which every request would go through.
    if let Some(answer) = Box::pin(reach::before(&state, &mut request)).await {
        return answer;
    }
    let mode = state.auth.mode();
    let arrived = time::now_unix();
    let kept_by_the_app = kept_by_the_app(request.uri().path());
    let bearer = bearer_token(request.headers());
    let mut session = None;
    let caller = if let Some(token) = bearer {
        let device = token.starts_with(auth::DEVICE_CREDENTIAL_PREFIX);
        let issued = token.starts_with(paapeos_core::credentials::CREDENTIAL_PREFIX);
        let mut kind = Some(ActorKind::Person);
        let mut grant = None;
        let mut owner = None;
        if device {
            session = state.auth.resume_credential(&token, arrived).await;
            let agent = request.headers().get(header::USER_AGENT);
            let agent = agent.and_then(|value| value.to_str().ok());
            if let (Some(session), Some(agent)) = (&session, agent) {
                state.auth.note_program(&session.id, agent);
            }
            // A program a person approved from another device; or, let in
            // for a person (ADR 44), that person's own device.
            kind = if session.as_ref().is_some_and(|session| session.for_person) {
                Some(ActorKind::Person)
            } else {
                Some(ActorKind::Client)
            };
            // What its approver let it read of their own things (ADR 52).
            grant = session.as_ref().and_then(|session| session.grant.clone());
            owner = session.as_ref().map(|session| {
                paapeos_core::credentials::holder(&session.principal.name).to_string()
            });
        }
        let principal = if issued {
            // A credential of the internal database, checked at every
            // request: a revoked one is refused at once (ADR 22).
            match state.auth.verify_credential(&token, arrived).await {
                Ok(Some(verified)) => {
                    kind = Some(verified.kind);
                    grant = verified.grant;
                    owner = Some(verified.owner);
                    Some(verified.principal)
                }
                Ok(None) => None,
                Err(error) => {
                    return (
                        StatusCode::SERVICE_UNAVAILABLE,
                        Json(serde_json::json!({ "error": error })),
                    )
                        .into_response()
                }
            }
        } else {
            match &session {
                Some(device) => Some(device.principal.clone()),
                None => state.auth.verify(&token),
            }
        };
        if principal.is_none()
            && !device
            && !issued
            && token.starts_with(paapeos_app::apps::SECRET_PREFIX)
            && state
                .service
                .installed_apps()
                .is_some_and(|apps| apps.enabled())
        {
            // An app's secret, while apps may be installed: only the routes
            // for apps read it (`guard` refuses it on every other route),
            // and the use case decides what it may do.
            request
                .extensions_mut()
                .insert(controllers::apps::AppSecret(token));
            Caller {
                kind: Some(ActorKind::App),
                ..Caller::nobody(mode)
            }
        } else if let Some(principal) = principal {
            let generation = identity_generation(&state, &principal, kind, grant.as_ref());
            Caller {
                principal: Some(principal),
                via: Via::Token,
                csrf: None,
                session: session.as_ref().map(|device| device.id.clone()),
                mode,
                machine: None,
                kind,
                owner,
                grant,
                generation,
                first_day: session.as_ref().and_then(|device| device.first_day),
                cookie_alone: session.as_ref().is_some_and(|device| device.cookie_alone),
            }
        } else {
            // A device credential or an issued one is never a machine's.
            let machine = match state.pool() {
                Some(pool) if !device && !issued => match pool.authenticate(&token).await {
                    Ok(machine) => machine,
                    Err(error) => {
                        return (
                            StatusCode::SERVICE_UNAVAILABLE,
                            Json(serde_json::json!({ "error": error.to_string() })),
                        )
                            .into_response()
                    }
                },
                _ => None,
            };
            let Some(machine) = machine else {
                let place = place_of_request(&state, &request);
                state.auth.refused_sign_in(&place).await;
                return unauthorized("invalid_token", "the bearer token is not valid");
            };
            Caller {
                principal: Some(Principal {
                    name: machine.actor,
                    role: Role::Machine,
                }),
                via: Via::Token,
                csrf: None,
                session: None,
                mode,
                machine: Some(machine.id),
                kind: Some(ActorKind::Machine),
                owner: None,
                grant: None,
                generation: 0,
                first_day: None,
                cookie_alone: false,
            }
        }
    } else {
        if let Some(cookie) = session_cookie(request.headers()) {
            session = state.auth.resume(cookie, arrived).await;
        }
        match &session {
            Some(session) => Caller {
                principal: Some(session.principal.clone()),
                via: Via::Session,
                csrf: Some(session.csrf.clone()),
                session: Some(session.id.clone()),
                mode,
                machine: None,
                kind: Some(ActorKind::Person),
                owner: None,
                grant: None,
                generation: state
                    .auth
                    .roster()
                    .generation(&session.principal.name)
                    .unwrap_or(0),
                first_day: session.first_day,
                cookie_alone: session.cookie_alone,
            },
            None => Caller::nobody(mode),
        }
    };
    let context = audit_context(&request, &caller);
    let renamed = cookie_value(request.headers(), OLD_SESSION_COOKIE).is_some();
    request.extensions_mut().insert(caller);
    let mut response = paapeos_app::audit::within(context, next.run(request)).await;
    if let Some(session) = session {
        if !kept_by_the_app && may_carry_a_session(&response) {
            if let Some(cookie) = state.auth.renew(&session, arrived).await {
                if let Ok(value) = HeaderValue::from_str(&cookie.header()) {
                    let headers = response.headers_mut();
                    headers.append(header::SET_COOKIE, value);
                    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
                }
            }
        }
    }
    if renamed && sets_a_session(&response) {
        // The browser holds the cookie under its new name, or none at all.
        if let Ok(value) = HeaderValue::from_str(&auth::SessionCookie::clear_old()) {
            response.headers_mut().append(header::SET_COOKIE, value);
        }
    }
    response
}

/// Where a request came from, as the limits count it.
fn place_of_request(state: &Shared, request: &Request) -> String {
    let peer = request
        .extensions()
        .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
        .map(|info| info.0);
    controllers::device::place_of(state, request.headers(), peer).1
}

/// The header a client names itself with in the audit log: `cli` is the
/// only value read; anything else is the API.
pub(crate) const CLIENT_HEADER: &str = "x-paapeos-client";
/// The header a caller gives a reason in, for the audit log. Untrusted.
pub(crate) const REASON_HEADER: &str = "x-paapeos-reason";

/// Through which front end a request came, and the reason it gives, for
/// every audit event its work writes (ADR 22). The MCP endpoint and the
/// routes of apps are named by what they are; a browser session is the
/// web; a bearer token is the API, or the command line when it says so.
/// What a client says about itself is a label, never a permission.
fn audit_context(request: &Request, caller: &Caller) -> paapeos_app::audit::AuditContext {
    use paapeos_core::model::AuditVia;
    let headers = request.headers();
    let path = request.uri().path();
    let via = if path == "/mcp" {
        AuditVia::Mcp
    } else if request
        .extensions()
        .get::<controllers::apps::AppSecret>()
        .is_some()
    {
        AuditVia::App
    } else if caller.via == Via::Token || path.starts_with("/api/") {
        let cli = headers
            .get(CLIENT_HEADER)
            .is_some_and(|value| value.as_bytes().eq_ignore_ascii_case(b"cli"));
        if cli {
            AuditVia::Cli
        } else {
            AuditVia::Api
        }
    } else {
        AuditVia::Web
    };
    let reason = headers
        .get(REASON_HEADER)
        .map(|value| String::from_utf8_lossy(value.as_bytes()).into_owned());
    paapeos_app::audit::AuditContext::new(via, reason.as_deref())
        .with_kind(caller.kind)
        .with_first_day(caller.first_day)
        .with_cookie_alone(caller.cookie_alone)
}

/// Whether the installed app's service worker keeps a copy of what `path`
/// answers (the offline page, the worker, its picture and the interface's
/// files): such an answer never carries a session's new secret, whatever it
/// says about caching.
fn kept_by_the_app(path: &str) -> bool {
    matches!(
        path,
        "/offline" | "/sw.js" | "/manifest.webmanifest" | "/shell/wallpapers/night-city.webp"
    ) || path.starts_with("/assets/")
}

/// Whether a session's new secret may ride on `response`: no cache may
/// keep it (it says nothing, or `no-store`), and it sets no session cookie
/// of its own.
fn may_carry_a_session(response: &Response) -> bool {
    let headers = response.headers();
    let uncached = headers
        .get(header::CACHE_CONTROL)
        .and_then(|value| value.to_str().ok())
        .is_none_or(|value| value.trim().eq_ignore_ascii_case("no-store"));
    uncached && !sets_a_session(response)
}

/// Whether `response` sets the session cookie, or takes it off.
fn sets_a_session(response: &Response) -> bool {
    response
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .any(|value| value.starts_with(&format!("{SESSION_COOKIE}=")))
}

/// The session cookie of a request. The name of before is read while there
/// is none of the new one, and only when it comes once: another host may
/// have planted a second.
pub(crate) fn session_cookie(headers: &HeaderMap) -> Option<&str> {
    cookie_value(headers, SESSION_COOKIE).or_else(|| {
        let mut old = cookie_values(headers, OLD_SESSION_COOKIE);
        old.next().filter(|_| old.next().is_none())
    })
}

/// Where a person's home is: the visual shell when it is on; else the
/// overview for who may read it; else the first section they may open; else
/// their devices.
pub(crate) fn home_of(state: &AppState, caller: &Caller) -> String {
    let first = state
        .sections
        .shown_to(caller.principal.as_ref())
        .into_iter()
        .find(|section| controllers::personal::seen_by(section, caller));
    home(
        state.server.shell,
        caller.may_read(),
        first.as_ref().map(|section| section.id.as_str()),
    )
}

fn home(shell: bool, may_read: bool, first_section: Option<&str>) -> String {
    match first_section {
        _ if shell => "/shell".to_string(),
        _ if may_read => "/".to_string(),
        Some(id) => format!("/sections/{id}"),
        None => "/sessions".to_string(),
    }
}

/// Where a person who has just signed in goes: `next` when it names a page,
/// else their home.
pub(crate) fn landing(state: &AppState, principal: Principal, next: &str) -> String {
    if next != "/" {
        return next.to_string();
    }
    let caller = Caller {
        principal: Some(principal),
        ..Caller::nobody(state.auth.mode())
    };
    home_of(state, &caller)
}

/// Keeps the page's address while it is drawn: a form on it comes back
/// there, and what a command left to say is said on it. And the theme of
/// whoever reads it.
async fn remember_page(State(state): State<Shared>, request: Request, next: Next) -> Response {
    let caller = request.extensions().get::<Caller>().cloned();
    let (look, menu) = match &caller {
        Some(caller) => {
            let (prefs, _) = shell::prefs_of(&state, caller).await;
            let look = shell::Look::of(&prefs, shell::server_theme(&state));
            (look, prefs.arrangement.menu.clone())
        }
        None => (
            shell::look_of(&state, &Caller::nobody(state.auth.mode())).await,
            Default::default(),
        ),
    };
    let asked = views::Asked::of(
        request
            .uri()
            .path_and_query()
            .map_or("/", |path| path.as_str()),
    );
    let drawn = views::ASKED.scope(asked, views::MENU.scope(menu, next.run(request)));
    views::LOOK.scope(look, drawn).await
}

/// Applies one route's access rule to the caller `identify` found. A
/// caller who is known but may not use the route (a machine on any other
/// route, a person on a machine's route, a member on a route that is not
/// open to members) is refused with 403.
async fn guard(
    state: Shared,
    access: Access,
    kind: Kind,
    members: bool,
    request: Request,
    next: Next,
) -> Response {
    if access != Access::App
        && request
            .extensions()
            .get::<controllers::apps::AppSecret>()
            .is_some()
    {
        // An app's secret is no one's token: elsewhere it is a bearer
        // token that is not valid, refused as any other.
        return unauthorized("invalid_token", "the bearer token is not valid");
    }
    let caller = request.extensions().get::<Caller>().cloned();
    let member = caller.as_ref().is_some_and(Caller::is_member);
    if member && !members && access != Access::Public {
        // A member reaches only the routes opened to members, whose use
        // cases show them what is in their audience (ADR 22). A person in
        // a browser is answered with their home, or a page saying so.
        if let Some(caller) = caller
            .as_ref()
            .filter(|_| kind == Kind::Page && request.method() == Method::GET)
        {
            if request.uri().path() == "/" {
                return Redirect::to(&home_of(&state, caller)).into_response();
            }
            return controllers::pages::not_yours(&state, caller, request.headers());
        }
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({ "error": "a member may not use this route" })),
        )
            .into_response();
    }
    let allowed = match (access, &caller) {
        (Access::Public, _) => true,
        (Access::Read, Some(caller)) => caller.may_read() || (members && member),
        (Access::Act, Some(caller)) => caller.is_person(),
        (Access::Machine, Some(caller)) => caller.machine.is_some(),
        (Access::App, _) => request
            .extensions()
            .get::<controllers::apps::AppSecret>()
            .is_some(),
        _ => false,
    };
    if allowed {
        return next.run(request).await;
    }
    if kind == Kind::Page {
        // A form that was sent comes back to the page that held it, and is
        // told that nothing of it was saved; a browser that brought a
        // session is told that it ended.
        let (back, why) = if request.method() == Method::GET {
            let asked = request
                .uri()
                .path_and_query()
                .map_or("/", |path| path.as_str());
            let ended = session_cookie(request.headers()).is_some();
            (asked.to_string(), if ended { "&why=ended" } else { "" })
        } else {
            (page_that_sent(request.headers()), "&why=unsaved")
        };
        return Redirect::to(&format!("/login?next={}{why}", percent_encode(&back)))
            .into_response();
    }
    if caller.is_some_and(|caller| caller.principal.is_some()) {
        let message = if access == Access::Machine {
            "only a machine of the pool, with its own credential, may call this route"
        } else {
            "a machine's credential only reaches the pool's routes about that machine"
        };
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({ "error": message })),
        )
            .into_response();
    }
    unauthorized(
        "invalid_request",
        "sign in: send an API token as Authorization: Bearer",
    )
}

/// The page of this site a form was sent from, as its `Referer` says; `/`
/// for any other.
fn page_that_sent(headers: &HeaderMap) -> String {
    let host = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    headers
        .get(header::REFERER)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<axum::http::Uri>().ok())
        .filter(|from| {
            from.authority()
                .is_some_and(|from| from.as_str().eq_ignore_ascii_case(host))
        })
        .and_then(|from| {
            from.path_and_query()
                .map(|path| safe_local_path(path.as_str()))
        })
        .unwrap_or_else(|| "/".to_string())
}

fn unauthorized(code: &str, message: &str) -> Response {
    let mut response = (
        StatusCode::UNAUTHORIZED,
        Json(serde_json::json!({ "error": message })),
    )
        .into_response();
    if let Ok(value) = HeaderValue::from_str(&format!("Bearer realm=\"paapeos\", error=\"{code}\""))
    {
        response
            .headers_mut()
            .insert(header::WWW_AUTHENTICATE, value);
    }
    response
}

/// Percent-encodes everything but unreserved characters and `/`.
fn percent_encode(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                (byte as char).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

/// A path on this site to go back to, or `/`: it must start with one `/`
/// and hold no backslash or control character, so a redirect never leaves.
pub(crate) fn safe_local_path(path: &str) -> String {
    let local = path.starts_with('/')
        && !path.starts_with("//")
        && !path.contains('\\')
        && !path.chars().any(char::is_control);
    if local {
        path.to_string()
    } else {
        "/".to_string()
    }
}

/// The value of one cookie.
pub(crate) fn cookie_value<'h>(headers: &'h HeaderMap, name: &'h str) -> Option<&'h str> {
    cookie_values(headers, name).next()
}

/// The values of every cookie called `name`.
fn cookie_values<'h>(headers: &'h HeaderMap, name: &'h str) -> impl Iterator<Item = &'h str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(move |pair| {
            let (key, value) = pair.trim().split_once('=')?;
            (key == name).then_some(value)
        })
}

/// A page on another site must not drive this server through the browser.
/// Clients that are not browsers send no `Origin` and pass.
pub(crate) fn same_origin(headers: &HeaderMap) -> bool {
    let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) else {
        return true;
    };
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    origin
        .split_once("://")
        .is_some_and(|(_, origin_host)| !host.is_empty() && origin_host.eq_ignore_ascii_case(host))
}

/// Whether the server runs in open mode: for the warning on every page.
pub(crate) fn is_open(caller: &Caller) -> bool {
    caller.mode == AuthMode::Open
}

/// Answers, before anything identifies a caller, what comes from paapeOS
/// itself.
///
/// The server's own command, on this machine, has routes that do not exist
/// for anybody else (ADR 86). And paapeOS may be listed among the apps it
/// probes: its own probe (recognised by the user agent every provider request
/// carries) gets a bare answer, so a probe never renders a page that would
/// probe again.
async fn answer_what_is_its_own(
    State(state): State<Shared>,
    request: Request,
    next: Next,
) -> Response {
    if local::is_the_command(&state, &request) {
        // Apart, so that no other request carries its size.
        return Box::pin(local::answer(state, request)).await;
    }
    let own = request
        .headers()
        .get(header::USER_AGENT)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|agent| agent.starts_with("paapeos/"));
    if own {
        return StatusCode::NO_CONTENT.into_response();
    }
    next.run(request).await
}

/// An HTML page. It asks Chromium browsers for the reader's motion
/// preference, so a reader who wants less motion gets no automatic refresh;
/// the security headers are added to every answer by `secure_headers`.
pub(crate) fn page(markup: maud::Html) -> Response {
    (
        [
            (header::CACHE_CONTROL, "no-store"),
            (
                header::HeaderName::from_static("accept-ch"),
                "Sec-CH-Prefers-Reduced-Motion",
            ),
            (
                header::VARY,
                "Sec-CH-Prefers-Reduced-Motion, Cookie, Accept-Language",
            ),
        ],
        Html(markup.into_string()),
    )
        .into_response()
}

/// The language cookie wins, then the browser's preference, then the default.
pub(crate) fn lang_from(headers: &HeaderMap, default: Lang) -> Lang {
    cookie_value(headers, LANG_COOKIE)
        .and_then(Lang::parse)
        .or_else(|| {
            headers
                .get(header::ACCEPT_LANGUAGE)
                .and_then(|value| value.to_str().ok())
                .and_then(accept_language)
        })
        .unwrap_or(default)
}

/// The first supported language of an `Accept-Language` header, by quality.
pub(crate) fn accept_language(header: &str) -> Option<Lang> {
    let mut candidates: Vec<(f32, usize, Lang)> = header
        .split(',')
        .enumerate()
        .filter_map(|(position, part)| {
            let mut pieces = part.split(';');
            let lang = Lang::parse(pieces.next()?)?;
            let quality = pieces
                .find_map(|p| p.trim().strip_prefix("q="))
                .and_then(|q| q.trim().parse::<f32>().ok())
                .unwrap_or(1.0);
            Some((quality, position, lang))
        })
        .collect();
    candidates.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    candidates.first().map(|candidate| candidate.2)
}

#[cfg(test)]
mod access_tests;
#[cfg(test)]
mod session_tests;

#[cfg(test)]
mod machine_session_tests;

#[cfg(test)]
mod audience_tests;
#[cfg(test)]
mod buttons_tests;
#[cfg(test)]
mod sso_tests;

#[cfg(test)]
mod pool_tests;

#[cfg(test)]
mod pool_page_tests;

#[cfg(test)]
mod apps_tests;
#[cfg(test)]
mod comms_tests;
#[cfg(test)]
mod files_tests;
#[cfg(test)]
mod forward_auth_tests;
#[cfg(test)]
mod media_tools_tests;
#[cfg(test)]
mod network_tests;
#[cfg(test)]
mod personal_tests;
#[cfg(test)]
mod reports_tests;
#[cfg(test)]
mod studio_tests;
#[cfg(test)]
mod workloads_tests;

#[cfg(test)]
mod tests {
    use super::*;

    use axum::body::Body;
    use axum::http::Request;
    use paapeos_app::Providers;
    use std::time::Duration;
    use tower::ServiceExt;

    fn app() -> Router {
        configured(Config::default())
    }

    fn configured(config: Config) -> Router {
        router(AppState {
            service: Arc::new(Service::new(
                Providers::default(),
                Vec::new(),
                Duration::from_millis(50),
            )),
            adapters: Vec::new(),
            config,
            server: ServerSettings::default(),
            auth: Auth::default(),
            i18n: I18n::load().expect("locales"),
            sections: SectionCatalog::default(),
            version: "test",
        })
    }

    async fn get_page(path: &str, header_name: &str, header_value: &str) -> (StatusCode, String) {
        let request = Request::builder()
            .uri(path)
            .header(header_name, header_value)
            .body(Body::empty())
            .unwrap();
        let response = app().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (status, String::from_utf8(bytes.to_vec()).unwrap())
    }

    async fn post_mcp(body: &str) -> (StatusCode, serde_json::Value) {
        let request = Request::builder()
            .method("POST")
            .uri("/mcp")
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let response = app().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let json = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
        (status, json)
    }

    #[tokio::test]
    async fn every_route_in_the_catalog_is_served() {
        for route in routes::catalog() {
            // Without apps or a bus built, their routes say they are off;
            // a person's routes need a token, an app's its secret; the
            // stream never ends. Each is tested in `apps_tests`.
            if route.method != "GET"
                || route.path.contains('{')
                || matches!(route.access, Access::Act | Access::App)
                || route.path.starts_with("/api/v1/events")
                || route.path == "/api/v1/apps/search"
                // A picture, served whether or not the shell is on.
                || route.path == "/shell/wallpapers/night-city.webp"
            {
                continue;
            }
            let (status, _) = get_page(route.path, "accept-language", "en").await;
            // A route for the signed-in sends a browser to sign in, and a
            // client is told to.
            let expected = match (route.access, route.kind) {
                // Single sign-on is not configured here, and says so.
                _ if route.path == "/login/sso/callback" => StatusCode::NOT_FOUND,
                // No internal authority is configured here: nothing to download.
                _ if route.path.starts_with("/trust/") || route.path == "/api/v1/trust" => {
                    StatusCode::NOT_FOUND
                }
                // Asked by a television, with its own credential.
                _ if route.path == "/api/v1/games/sent" => StatusCode::FORBIDDEN,
                // Neither is there without `[forward_auth]`.
                _ if route.path == "/forward-auth" || route.path == "/login/continue" => {
                    StatusCode::NOT_FOUND
                }
                // Nor any of these without `[openid_provider]`.
                _ if route.path.starts_with("/openid/")
                    || route.path.starts_with("/.well-known/") =>
                {
                    StatusCode::NOT_FOUND
                }
                // It names what to play in its query.
                _ if matches!(route.path, "/games/send" | "/games/play") => StatusCode::NOT_FOUND,
                // No pool here: no install script.
                _ if route.path.starts_with("/install") => StatusCode::NOT_FOUND,
                // TV assets are served only when their directory is explicitly set.
                _ if route.path.starts_with("/tv") => StatusCode::NOT_FOUND,
                // The visual shell is off by default: all of it answers 404.
                _ if route.path.starts_with("/shell")
                    || route.path.starts_with("/api/v1/shell") =>
                {
                    StatusCode::NOT_FOUND
                }
                (Access::Act, Kind::Page) => StatusCode::SEE_OTHER,
                (Access::Act, _) => StatusCode::UNAUTHORIZED,
                _ => StatusCode::OK,
            };
            assert_eq!(status, expected, "{}", route.path);
        }
    }

    #[tokio::test]
    async fn the_catalog_is_served_and_lists_itself() {
        let (status, body) = get_page("/api/v1/routes", "accept", "application/json").await;
        assert_eq!(status, StatusCode::OK);
        let json: serde_json::Value = serde_json::from_str(&body).unwrap();
        let routes = json.as_array().expect("an array of routes");
        assert_eq!(routes.len(), routes::catalog().len());
        assert!(routes
            .iter()
            .any(|r| r["path"] == "/api/v1/routes" && r["method"] == "GET" && r["kind"] == "api"));
        assert!(routes
            .iter()
            .any(|r| r["path"] == "/mcp" && r["method"] == "POST"));
    }

    #[tokio::test]
    async fn mcp_initializes_with_a_version_the_client_asked_for() {
        let (status, json) = post_mcp(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json["id"], 1);
        assert_eq!(json["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(json["result"]["serverInfo"]["name"], "paapeos");
        let (_, json) = post_mcp(
            r#"{"jsonrpc":"2.0","id":2,"method":"initialize","params":{"protocolVersion":"1999-01-01"}}"#,
        )
        .await;
        assert_eq!(json["result"]["protocolVersion"], "2025-06-18");
    }

    #[tokio::test]
    async fn mcp_lists_every_tool_and_each_one_answers() {
        let (_, json) = post_mcp(r#"{"jsonrpc":"2.0","id":"a","method":"tools/list"}"#).await;
        let tools = json["result"]["tools"].as_array().expect("tools");
        // The reads, the caller's own reads, the credentials of programs,
        // and one tool per action of the catalog (none of an app here).
        assert_eq!(
            tools.len(),
            mcp::TOOLS.len()
                + mcp::PERSON_READS.len()
                + mcp::WORKLOAD_TOOLS.len()
                + mcp::MEDIA_READS.len()
                + mcp_studio::STUDIO_READS.len()
                + mcp_personal::PERSONAL_READS.len()
                + mcp::CREDENTIAL_TOOLS.len()
                + mcp::action_tools(&[]).len()
        );
        let restart = tools
            .iter()
            .find(|tool| tool["name"] == "restart_workload")
            .expect("the restart tool is listed");
        assert_eq!(restart["annotations"]["destructiveHint"], true);
        assert_eq!(restart["annotations"]["readOnlyHint"], false);
        for tool in mcp::TOOLS.iter() {
            let body = format!(
                r#"{{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{{"name":"{}","arguments":{{}}}}}}"#,
                tool.name
            );
            let (status, json) = post_mcp(&body).await;
            assert_eq!(status, StatusCode::OK, "{}", tool.name);
            assert_eq!(json["result"]["isError"], false, "{}", tool.name);
            let text = json["result"]["content"][0]["text"].as_str().unwrap_or("");
            assert!(!text.is_empty(), "{}", tool.name);
        }
    }

    #[tokio::test]
    async fn mcp_refuses_what_it_does_not_know() {
        // resources/list is known since the reference became resources
        // (ADR 21); prompts are not.
        let (_, json) = post_mcp(r#"{"jsonrpc":"2.0","id":1,"method":"prompts/list"}"#).await;
        assert_eq!(json["error"]["code"], -32601);
        let (_, json) = post_mcp(r#"{"jsonrpc":"2.0","id":1,"method":"resources/list"}"#).await;
        assert!(json["result"]["resources"].is_array());
        let (_, json) = post_mcp(
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"reboot"}}"#,
        )
        .await;
        assert_eq!(json["error"]["code"], -32602);
        let (status, json) = post_mcp("not json").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(json["error"]["code"], -32700);
    }

    #[tokio::test]
    async fn mcp_notifications_get_no_answer_and_get_is_not_offered() {
        let (status, json) =
            post_mcp(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).await;
        assert_eq!(status, StatusCode::ACCEPTED);
        assert!(json.is_null());
        let (status, _) = get_page("/mcp", "accept", "text/event-stream").await;
        assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
    }

    #[tokio::test]
    async fn the_service_map_is_a_page_an_endpoint_and_a_tool() {
        let (status, body) = get_page("/services", "accept-language", "en").await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            body.contains("[[services]]"),
            "an empty map says how to add one"
        );
        let (status, body) = get_page("/api/v1/services", "accept", "application/json").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body.trim(), "[]");
        let (status, body) = get_page("/api/v1/adapters", "accept", "application/json").await;
        assert_eq!(status, StatusCode::OK);
        assert!(serde_json::from_str::<serde_json::Value>(&body)
            .unwrap()
            .is_array());
    }

    #[tokio::test]
    async fn every_module_page_renders_without_any_provider() {
        for module in Module::ALL {
            let (status, body) = get_page(routes::page_path(module), "accept-language", "en").await;
            assert_eq!(status, StatusCode::OK, "{}", routes::page_path(module));
            assert!(body.contains("<main"), "{}", routes::page_path(module));
        }
    }

    #[tokio::test]
    async fn the_page_language_follows_the_browser() {
        let i18n = I18n::load().unwrap();
        for lang in Lang::ALL {
            let (_, body) = get_page("/", "accept-language", lang.code()).await;
            assert!(body.contains(&format!("<html lang=\"{}\"", lang.code())));
            assert!(body.contains(i18n.t(lang, "nav.storage")));
        }
    }

    #[tokio::test]
    async fn the_language_cookie_wins_over_the_browser() {
        let request = Request::builder()
            .uri("/")
            .header("accept-language", "en")
            .header("cookie", "other=1; paapeos_lang=pt")
            .body(Body::empty())
            .unwrap();
        let response = app().oneshot(request).await.unwrap();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert!(String::from_utf8_lossy(&bytes).contains("<html lang=\"pt\""));
    }

    #[tokio::test]
    async fn choosing_a_language_sets_the_cookie_and_stays_on_site() {
        let request = Request::builder()
            .uri("/lang/es")
            .header("referer", "http://example.test/storage?x=1")
            .body(Body::empty())
            .unwrap();
        let response = app().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        assert_eq!(response.headers()[header::LOCATION], "/storage?x=1");
        let cookie = response.headers()[header::SET_COOKIE].to_str().unwrap();
        assert!(cookie.starts_with("paapeos_lang=es;"));
    }

    #[tokio::test]
    async fn its_own_probe_gets_a_bare_answer() {
        let (status, body) = get_page("/", "user-agent", "paapeos/0.1.1").await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        assert!(body.is_empty());
    }

    #[tokio::test]
    async fn an_unknown_language_is_not_found() {
        let (status, _) = get_page("/lang/xx", "accept-language", "en").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn the_api_reports_unconfigured_sections_honestly() {
        let (status, body) = get_page("/api/v1/infra", "accept", "application/json").await;
        assert_eq!(status, StatusCode::OK);
        let json: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(json["machines"]["state"], "not_configured");
        for path in ["/api/v1/agents", "/api/v1/network", "/api/v1/networking"] {
            let (status, body) = get_page(path, "accept", "application/json").await;
            assert_eq!(status, StatusCode::OK, "{path}");
            assert!(body.contains("not_configured"), "{path}");
        }
    }

    #[tokio::test]
    async fn the_context_for_agents_is_markdown_with_honest_states() {
        for path in ["/api/v1/context", "/context.md"] {
            let (status, body) = get_page(path, "accept", "text/markdown").await;
            assert_eq!(status, StatusCode::OK, "{path}");
            assert!(body.starts_with("# paapeOS: context for agents"), "{path}");
            assert!(body.contains("Nothing needs attention."), "{path}");
            assert!(body.contains("## Machines\n\nNot configured."), "{path}");
            assert!(body.contains("## Networking\n\nNot configured."), "{path}");
            assert!(!body.contains("## Inventory"), "{path}");
            assert!(!body.contains("## Routes"), "{path}");

            let full = format!("{path}?detail=full");
            let (status, body) = get_page(&full, "accept", "text/markdown").await;
            assert_eq!(status, StatusCode::OK, "{full}");
            assert!(
                body.contains("## Inventory\n\nNo machine is declared."),
                "{full}"
            );
            assert!(body.contains("- GET /api/v1/overview:"), "{full}");
        }
        let (status, _) = get_page("/context.md?detail=some", "accept", "text/markdown").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn the_owners_notes_come_before_the_live_state() {
        let service = Service::new(Providers::default(), Vec::new(), Duration::from_millis(50));
        let snapshot = service.snapshot().await;
        let mut live = context::Live::default();
        context::modules(&mut live, &snapshot, None);
        let notes = Some("Never reboot the NAS.\n\n");
        let body = context::render("Lab", "9.9.9", notes, &[], context::Detail::Full, &live);
        let notes = body
            .find("Never reboot the NAS.")
            .expect("notes are included");
        let live = body.find("## Needs attention").expect("live state follows");
        assert!(notes < live);
        assert!(body.contains("paapeOS 9.9.9"));
    }

    #[tokio::test]
    async fn networking_context_keeps_unknown_rates_and_failed_tests_honest() {
        let service = Service::new(Providers::default(), Vec::new(), Duration::from_millis(50));
        let mut snapshot = service.snapshot().await;
        snapshot.networking = serde_json::from_value(serde_json::json!({
            "ports": { "state": "not_configured" },
            "health": { "state": "not_configured" },
            "builtin_speedtest": {
                "status": { "enabled": true, "running": false, "interval_minutes": 60, "retention": 100 },
                "results": [{ "download_bits_per_second": 12_000_000 }]
            },
            "speed_tests": [{
                "name": "External test",
                "data": { "state": "ready", "data": { "total": 1, "results": [{ "error": "timeout" }] } }
            }],
            "bandwidth": [{
                "name": "Interface monitoring",
                "data": { "state": "ready", "data": { "interfaces": [], "receive_bytes_per_second": null, "transmit_bytes_per_second": 0 } }
            }]
        })).unwrap();
        let mut live = context::Live::default();
        context::modules(&mut live, &snapshot, None);
        let body = context::render("Lab", "9.9.9", None, &[], context::Detail::Summary, &live);
        assert!(body.contains("latest 12.0 Mbps down, unknown up"));
        assert!(body.contains("latest failed (timeout)"));
        assert!(body.contains("unknown in, 0 B/s out"));
    }

    #[tokio::test]
    async fn every_screen_is_served_as_blocks_for_other_front_ends() {
        for module in Module::ALL {
            let path = format!("/api/v1/ui/{}", module.slug());
            let (status, body) = get_page(&path, "accept-language", "pt").await;
            assert_eq!(status, StatusCode::OK, "{path}");
            let json: serde_json::Value = serde_json::from_str(&body).unwrap();
            assert_eq!(json["module"], module.slug(), "{path}");
            assert!(json["title"].is_string(), "{path}");
            assert!(
                json["blocks"]
                    .as_array()
                    .is_some_and(|blocks| !blocks.is_empty()),
                "{path}"
            );
        }
        let (status, _) = get_page("/api/v1/ui/nonsense", "accept-language", "en").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    #[test]
    fn the_inventory_lists_what_the_owner_declared() {
        let host = paapeos_core::config::HostEntry {
            name: "nas".to_string(),
            address: Some("10.0.0.2".to_string()),
            role: Some("storage".to_string()),
            os: None,
            hardware: None,
            access: Some("ssh by key".to_string()),
            runs: vec!["media server".to_string()],
            notes: None,
        };
        let text = context::inventory(&[host]);
        assert!(text.contains("- **nas** · 10.0.0.2 · storage\n"));
        assert!(text.contains("  - runs: media server\n"));
        assert!(text.contains("  - access: ssh by key\n"));
    }

    #[tokio::test]
    async fn topology_is_accessible_escaped_and_can_be_focused() {
        let app = configured(
            Config::from_toml(
                r#"
            [[inventory]]
            name = "A&B"
            access = "omit this"
            [[inventory]]
            name = "B"
            [[inventory]]
            name = "C"
            [[inventory]]
            name = "isolated"
            [[topology.links]]
            from = "A&B"
            to = "B"
            label = "<script>bad()</script>"
            [[topology.links]]
            from = "A&B"
            to = "C"
            [[topology.links]]
            from = "B"
            to = "C"
            [[topology.links]]
            from = "B"
            to = "C"
            from_port = "2"
        "#,
            )
            .unwrap(),
        );
        let pt = &[("accept-language", "pt")];
        let (_, _, infra) = get_full(app.clone(), "/infra", pt).await;
        assert!(infra.contains("href=\"/infra/topology\""));
        let (status, _, page) = get_full(app.clone(), "/infra/topology", pt).await;
        assert_eq!(status, StatusCode::OK);
        assert!(page.contains("Topologia do lab"));
        assert!(page.contains("node=A%26B"));
        assert!(page.contains("isolated"));
        assert!(page.contains("?view=physical"));
        assert!(page.contains("value=\"A&amp;B\""));
        let (_, _, empty) = get_full(app.clone(), "/infra/topology?view=logical", pt).await;
        assert!(empty.contains("Nenhuma fonte informou"));
        assert!(!empty.contains("[[inventory]]"));
        let (_, _, logical) =
            get_full(app.clone(), "/api/v1/infra/topology?view=logical", pt).await;
        let projected: paapeos_core::topology::Topology = serde_json::from_str(&logical).unwrap();
        assert!(projected.devices.is_empty() && projected.links.is_empty());
        let (_, _, filtered) =
            get_full(app.clone(), "/infra/topology?view=physical&node=A%26B", pt).await;
        assert!(filtered.contains("node=B&amp;view=physical"));
        assert!(filtered.contains("svg=true&amp;view=physical&amp;node=A%26B"));
        assert_eq!(
            get_full(app.clone(), "/api/v1/infra/topology?view=other", pt)
                .await
                .0,
            StatusCode::BAD_REQUEST
        );
        for path in [
            "/infra/topology?svg=true",
            "/infra/topology?node=A%26B&svg=true",
        ] {
            let (status, headers, svg) = get_full(app.clone(), path, pt).await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(headers[header::CACHE_CONTROL], "no-store");
            assert!(headers[header::CONTENT_TYPE]
                .to_str()
                .unwrap()
                .starts_with("image/svg+xml"));
            assert!(svg.starts_with("<svg ") && svg.ends_with("</svg>"));
            assert!(svg.contains("A&amp;B") && svg.contains("&lt;script&gt;"));
            assert!(!svg.contains("href=") && !svg.contains("<script>"));
            assert_eq!(svg.contains("isolated"), !path.contains("node="));
        }
        let (_, _, data) = get_full(app.clone(), "/api/v1/infra/topology", pt).await;
        assert!(!data.contains("omit this"));
        let graph: paapeos_core::topology::Topology = serde_json::from_str(&data).unwrap();
        assert_eq!(graph.links.len(), 4);
        assert_eq!(graph.devices.len(), 4);
        // A front end opens the topology as a place, in its own window.
        let opened = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/ui/open")
                    .header("accept-language", "pt")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"kind": "topology"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(opened.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(opened.into_body(), usize::MAX)
            .await
            .unwrap();
        let screen: paapeos_core::presentation::ui::Screen =
            serde_json::from_slice(&bytes).unwrap();
        assert!(serde_json::to_string(&screen).unwrap().contains("isolated"));
        assert_eq!(
            get_full(app, "/infra/topology?node=unknown", pt).await.0,
            StatusCode::NOT_FOUND
        );
    }

    #[tokio::test]
    async fn empty_topology_offers_configuration_instead_of_a_fake_map() {
        let (_, body) = get_page("/infra/topology", "accept-language", "en").await;
        assert!(body.contains("[[inventory]]"));
        assert!(!body.contains("map-viewport"));
    }

    #[tokio::test]
    async fn the_inventory_is_an_endpoint() {
        let (status, body) = get_page("/api/v1/inventory", "accept", "application/json").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body.trim(), "[]");
    }

    #[tokio::test]
    async fn a_screen_is_written_in_the_language_asked_for() {
        let i18n = I18n::load().unwrap();
        for lang in Lang::ALL {
            let (_, body) = get_page("/api/v1/ui/vault", "accept-language", lang.code()).await;
            let json: serde_json::Value = serde_json::from_str(&body).unwrap();
            assert_eq!(json["title"], i18n.t(lang, "nav.vault"));
        }
    }

    async fn get_full(
        app: Router,
        path: &str,
        headers: &[(&str, &str)],
    ) -> (StatusCode, HeaderMap, String) {
        let mut request = Request::builder().uri(path);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let response = app
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (
            status,
            headers,
            String::from_utf8_lossy(&bytes).into_owned(),
        )
    }

    #[tokio::test]
    async fn an_unknown_address_gets_a_page_for_people_and_json_for_clients() {
        let (status, headers, body) =
            get_full(app(), "/nowhere", &[("accept-language", "pt")]).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert!(headers[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("text/html"));
        assert!(body.contains("Página não encontrada"));
        assert!(body.contains("class=\"rail\""), "the navigation is there");
        let (status, headers, body) = get_full(app(), "/api/v1/nowhere", &[]).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert!(headers[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("application/json"));
        assert!(body.contains("\"not_found\""));
    }

    #[tokio::test]
    async fn every_answer_carries_the_security_headers() {
        for path in [
            "/",
            "/api/v1/overview",
            "/context.md",
            "/nowhere",
            "/api/v1/ui/x",
            "/tv/not-an-asset",
        ] {
            let (_, headers, _) = get_full(app(), path, &[]).await;
            assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff", "{path}");
            assert_eq!(headers[header::CACHE_CONTROL], "no-store", "{path}");
            let policy = headers[header::CONTENT_SECURITY_POLICY].to_str().unwrap();
            assert!(!policy.contains("unsafe-inline"), "{path}");
            assert!(policy.contains("script-src 'self'"), "{path}");
            assert!(policy.contains("object-src 'none'"), "{path}");
        }
        let (_, headers, _) = get_full(app(), "/assets/app.css", &[]).await;
        assert_eq!(headers[header::CACHE_CONTROL], "public, max-age=86400");
        let (status, _, _) = get_full(app(), "/tv/not-an-asset", &[]).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn pages_carry_no_inline_style_or_script() {
        for module in Module::ALL {
            let (_, _, body) = get_full(app(), routes::page_path(module), &[]).await;
            assert!(!body.contains("style="), "{}", routes::page_path(module));
            assert!(!body.contains("<script>"), "{}", routes::page_path(module));
            assert!(body.contains("<script src=\"/assets/pwa.js?v=test\" defer>"));
        }
        let (_, _, body) = get_full(app(), "/login", &[]).await;
        assert!(!body.contains("style="));
    }

    #[tokio::test]
    async fn the_reader_chooses_the_theme_and_the_refresh() {
        let request = Request::builder()
            .uri("/theme/dark")
            .header("referer", "http://example.test/infra")
            .body(Body::empty())
            .unwrap();
        let response = app().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        assert_eq!(response.headers()[header::LOCATION], "/infra");
        let cookie = response.headers()[header::SET_COOKIE].to_str().unwrap();
        assert!(cookie.starts_with("paapeos_theme=dark;") && !cookie.contains("Secure"));

        let (_, _, body) = get_full(app(), "/", &[("cookie", "paapeos_theme=dark")]).await;
        assert!(body.contains("href=\"/theme.css?base=dark\""));
        assert!(body.contains("http-equiv=\"refresh\""));
        let (_, _, body) = get_full(app(), "/", &[("cookie", "paapeos_refresh=off")]).await;
        assert!(!body.contains("http-equiv=\"refresh\""));
        assert!(body.contains("href=\"/refresh/on\""));
        let (_, headers, body) =
            get_full(app(), "/", &[("sec-ch-prefers-reduced-motion", "reduce")]).await;
        assert!(!body.contains("http-equiv=\"refresh\""));
        assert!(headers["accept-ch"]
            .to_str()
            .unwrap()
            .contains("Sec-CH-Prefers-Reduced-Motion"));
        let (status, _, _) = get_full(app(), "/theme/pink", &[]).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn the_language_cookie_sticks_over_plain_http() {
        // Browsers drop a `Secure` cookie set over `http://`; the choice of
        // language must work for a server reached over HTTP on a LAN.
        let (_, headers, _) = get_full(app(), "/lang/pt", &[]).await;
        let cookie = headers[header::SET_COOKIE].to_str().unwrap();
        assert!(cookie.starts_with("paapeos_lang=pt;"), "{cookie}");
        assert!(!cookie.contains("Secure"), "{cookie}");
    }

    #[tokio::test]
    async fn the_interface_can_be_installed_as_an_app() {
        let (status, headers, body) = get_full(app(), "/manifest.webmanifest", &[]).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(headers[header::CONTENT_TYPE], "application/manifest+json");
        let manifest: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(manifest["start_url"], "/");
        assert_eq!(manifest["display"], "standalone");
        let icons = manifest["icons"].as_array().unwrap();
        for size in ["192x192", "512x512"] {
            assert!(icons.iter().any(|icon| icon["sizes"] == size), "{size}");
        }
        assert!(icons.iter().any(|icon| icon["purpose"] == "maskable"));
        for icon in icons {
            let (status, _, _) = get_full(app(), icon["src"].as_str().unwrap(), &[]).await;
            assert_eq!(status, StatusCode::OK, "{icon}");
        }
        let (status, headers, body) = get_full(app(), "/sw.js", &[]).await;
        assert_eq!(status, StatusCode::OK);
        assert!(headers[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("text/javascript"));
        assert!(
            body.contains("paapeos-test"),
            "the cache is named by version"
        );
        let (status, _, body) = get_full(app(), "/offline", &[]).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("paapeOS is restarting"));
        assert!(body.contains("data-restarting"));
        // What tells the worker an answer of the server from a proxy's.
        assert!(headers.contains_key("x-paapeos"));
        let (_, _, body) = get_full(app(), "/", &[]).await;
        assert!(body.contains("rel=\"manifest\""));
        assert!(body.contains("name=\"theme-color\""));
    }

    struct Slow;

    #[paapeos_core::async_trait]
    impl paapeos_core::ports::MachineProvider for Slow {
        async fn machines(
            &self,
        ) -> paapeos_core::ports::ProviderResult<Vec<paapeos_core::model::Machine>> {
            tokio::time::sleep(Duration::from_secs(3)).await;
            Ok(Vec::new())
        }
        async fn filesystems(
            &self,
        ) -> paapeos_core::ports::ProviderResult<Vec<paapeos_core::model::Filesystem>> {
            Ok(Vec::new())
        }
    }

    #[tokio::test]
    async fn a_slow_page_says_it_is_loading_and_asks_again() {
        let providers = Providers {
            machines: vec![paapeos_core::ports::Sourced::new("metrics", Arc::new(Slow))],
            ..Providers::default()
        };
        let app = router(AppState {
            service: Arc::new(Service::new(providers, Vec::new(), Duration::from_secs(10))),
            adapters: Vec::new(),
            config: Config::default(),
            server: ServerSettings {
                deadline_seconds: 1,
                ..ServerSettings::default()
            },
            auth: Auth::default(),
            i18n: I18n::load().expect("locales"),
            sections: SectionCatalog::default(),
            version: "test",
        });
        let started = std::time::Instant::now();
        let (status, _, body) = get_full(app, "/infra", &[("accept-language", "en")]).await;
        assert!(started.elapsed() < Duration::from_secs(2));
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("Still loading"));
        assert!(body.contains("content=\"2\""), "asks again soon");
    }

    #[test]
    fn accept_language_honours_quality_then_order() {
        assert_eq!(
            accept_language("de-DE,pt-BR;q=0.8,en;q=0.9"),
            Some(Lang::En)
        );
        assert_eq!(accept_language("es,en"), Some(Lang::Es));
        assert_eq!(accept_language("de,fr"), None);
    }
}
#[cfg(test)]
mod shell_tests;

#[cfg(test)]
mod home_tests {
    use super::home;

    #[test]
    fn a_home_is_the_shell_the_overview_a_section_or_the_devices() {
        assert_eq!(home(true, false, Some("home")), "/shell");
        assert_eq!(home(true, true, None), "/shell");
        assert_eq!(home(false, true, Some("home")), "/");
        assert_eq!(home(false, false, Some("home")), "/sections/home");
        assert_eq!(home(false, false, None), "/sessions");
    }
}
