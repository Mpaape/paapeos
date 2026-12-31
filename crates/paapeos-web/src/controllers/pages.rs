//! Pages: every module as server-rendered HTML.

use crate::auth::{AuthMode, Caller};
use crate::controllers::actions::server_url;
use crate::prefs::{self, Theme, REFRESH_COOKIE, THEME_COOKIE};
use crate::{gate_view, page, render, views, Shared, LANG_COOKIE};
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Json, Redirect, Response};
use axum::Extension;
use paapeos_app::network_place::without_the_way_to_the_map;
use paapeos_app::pool::install::{line, sh_quote, Action, System};
use paapeos_app::screens::pool::{self as screens, FormState, PoolOverview, TaskPage};
use paapeos_core::api::pool::PoolRefusalKind;
use paapeos_core::games::GameQuery;
use paapeos_core::model::{time, Module};
use paapeos_core::pool::TaskId;
use paapeos_core::presentation::forms;
use paapeos_core::presentation::i18n::{Lang, TextKey};
use paapeos_core::presentation::ui::{Screen, Target};
use paapeos_core::shell::launcher::{CodeTab, NetworkTab};

/// Every module page is the same three steps: ask the kernel for the screen,
/// in the reader's language, and draw its blocks.
///
/// The screen is built in a task of its own. When it takes longer than the
/// request's deadline, the reader gets a page that says so and asks again in
/// a moment, while the task finishes and fills the use cases' caches.
async fn show(state: &Shared, headers: &HeaderMap, caller: &Caller, module: Module) -> Response {
    let cx = state.ctx(headers, caller, Some(module));
    if state.service.shows(module, caller.principal.as_ref()) {
        crate::controllers::api::read_again(state, module);
    }
    let task = {
        let (state, caller, lang) = (state.clone(), caller.clone(), cx.lang);
        tokio::spawn(async move {
            let asker = caller.asker();
            let texts = state.texts_as(lang, &asker);
            let mut screen = state.service.screen(module, &texts).await;
            if let Some(tab) = NetworkTab::of(module) {
                // The page has the bar of the network's tabs, the map first,
                // and is called as its tab is.
                without_the_way_to_the_map(&mut screen);
                screen.title = texts.t(&format!("map.tab.{}", tab.slug()));
            }
            screen
        })
    };
    match tokio::time::timeout(state.server.deadline(), task).await {
        Ok(Ok(screen)) => page(render::screen(&cx, &screen)),
        Ok(Err(_)) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            page(views::loading(&cx, cx.t(module.text_key()))),
        )
            .into_response(),
        Err(_) => page(views::loading(&cx, cx.t(module.text_key()))),
    }
}

/// `GET /`: where the address of the server, the wordmark and "Close" lead.
/// With the visual shell on it is the home, the only page on which a
/// request of another device rises (ADR 86).
pub(crate) async fn front(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    if state.server.shell {
        return Redirect::to(&crate::home_of(&state, &caller)).into_response();
    }
    show(&state, &headers, &caller, Module::Overview).await
}

pub(crate) async fn overview(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    show(&state, &headers, &caller, Module::Overview).await
}

pub(crate) async fn apps(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    show(&state, &headers, &caller, Module::Apps).await
}

pub(crate) async fn media(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    show(&state, &headers, &caller, Module::Media).await
}

#[derive(serde::Deserialize)]
pub(crate) struct CodeQuery {
    #[serde(default)]
    q: Option<String>,
}

/// `GET /code`: the active projects, and the tabs of the code.
pub(crate) async fn code(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    code_page(&state, &caller, &headers, CodeTab::Projects, None).await
}

/// `GET /code/repositories?q=`: every repository, filtered by `q`.
pub(crate) async fn code_repositories(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    axum::extract::Query(query): axum::extract::Query<CodeQuery>,
) -> Response {
    code_page(
        &state,
        &caller,
        &headers,
        CodeTab::Repositories,
        query.q.as_deref(),
    )
    .await
}

async fn code_page(
    state: &Shared,
    caller: &Caller,
    headers: &HeaderMap,
    tab: CodeTab,
    q: Option<&str>,
) -> Response {
    let cx = state.ctx(headers, caller, Some(Module::Code));
    let asker = caller.asker();
    let tx = state.texts_as(cx.lang, &asker);
    let Some(mut screen) = state.service.code_tab(tab, q, &tx).await else {
        return (StatusCode::NOT_FOUND, page(views::not_found(&cx))).into_response();
    };
    screen.title = tx.t(&format!("code.tab.{}", tab.slug()));
    page(render::screen(&cx, &screen)).into_response()
}

pub(crate) async fn agents(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    show(&state, &headers, &caller, Module::Agents).await
}

pub(crate) async fn network(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    show(&state, &headers, &caller, Module::Network).await
}

pub(crate) async fn networking(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    show(&state, &headers, &caller, Module::Networking).await
}

pub(crate) async fn infra(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    show(&state, &headers, &caller, Module::Infra).await
}

pub(crate) async fn storage(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    show(&state, &headers, &caller, Module::Storage).await
}

pub(crate) async fn monitoring(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    show(&state, &headers, &caller, Module::Monitoring).await
}

/// Query of the list a group of health checks opens.
#[derive(serde::Deserialize)]
pub(crate) struct ChecksQuery {
    #[serde(default)]
    group: Option<String>,
}

/// `GET /monitoring/checks?group=`: the health checks of one group.
pub(crate) async fn monitoring_checks(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    axum::extract::Query(query): axum::extract::Query<ChecksQuery>,
) -> Response {
    let cx = state.ctx(&headers, &caller, Some(Module::Monitoring));
    let asker = caller.asker();
    let tx = state.texts_as(cx.lang, &asker);
    let screen = state
        .service
        .check_list_screen(&tx, query.group.as_deref())
        .await;
    page(render::screen(&cx, &screen)).into_response()
}

pub(crate) async fn machine_learning(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    show(&state, &headers, &caller, Module::Ml).await
}

pub(crate) async fn vault(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    show(&state, &headers, &caller, Module::Vault).await
}

pub(crate) async fn services(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    show(&state, &headers, &caller, Module::Services).await
}

pub(crate) async fn pool(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    show(&state, &headers, &caller, Module::Pool).await
}

/// The screen of a place a screen leads to (a [`Target`]), with the status
/// that says how it went: what `/pool/tasks/{id}`, `/pool/enrol` and
/// `/pool/tasks/new` draw as pages and `POST /api/v1/ui/open` answers as
/// JSON. `None` for a place this build does not know.
pub(crate) async fn place_screen(
    state: &Shared,
    caller: &Caller,
    tx: &paapeos_app::screens::Texts<'_>,
    target: &Target,
) -> Option<(StatusCode, Screen)> {
    let now = time::now_unix();
    if let Target::Module { module } = target {
        return Some((StatusCode::OK, state.service.screen(*module, tx).await));
    }
    if let Target::Studio { part } = target {
        if !paapeos_core::studio::StudioPart::ALL.contains(part) {
            return None;
        }
        return Some((
            StatusCode::OK,
            state
                .service
                .studio_part_screen(tx, &caller.asker(), *part)
                .await,
        ));
    }
    if let Target::UpdatesItem { item } = target {
        return Some(match state.service.updates_item_screen(item, tx).await {
            Some(screen) => (StatusCode::OK, screen),
            None => return None,
        });
    }
    if let Target::Settings { part, item } = target {
        if !paapeos_core::settings::SettingsPart::ALL.contains(part) {
            return None;
        }
        let (status, screen) = state
            .service
            .settings_screen(tx, Some(*part), item.as_deref())
            .await;
        return Some((
            StatusCode::from_u16(status).unwrap_or(StatusCode::OK),
            screen,
        ));
    }
    if let Target::SecurityService { service } = target {
        return Some(
            match state.service.security_service_screen(service, tx).await {
                Some(screen) => (StatusCode::OK, screen),
                None => (
                    StatusCode::NOT_FOUND,
                    paapeos_app::screens::security::not_found(tx, service),
                ),
            },
        );
    }
    if let Target::Updates = target {
        return Some((StatusCode::OK, state.service.updates_screen(tx).await));
    }
    if matches!(target, Target::Packages { .. } | Target::PackageWays { .. }) {
        return Some(Box::pin(packages_place(state, tx, target)).await);
    }
    if let Target::Trust = target {
        return Some((StatusCode::OK, state.service.trust_screen(tx, None).await));
    }
    if let Target::Machine { machine, measure } = target {
        let screen = state
            .service
            .machine_screen(tx, machine, measure.as_deref());
        return Some(match Box::pin(screen).await {
            Some(screen) => (StatusCode::OK, screen),
            None => (
                StatusCode::NOT_FOUND,
                paapeos_app::screens::machines::not_found(tx, machine),
            ),
        });
    }
    if let Target::Workload {
        source,
        scope,
        name,
        logs,
    } = target
    {
        let workload =
            paapeos_core::model::WorkloadRef::new(source.clone(), scope.clone(), name.clone());
        return Some(
            crate::controllers::workloads::screen_of(state, caller, tx, &workload, *logs).await,
        );
    }
    if let Target::Topology = target {
        // The old address leads to the same map the shell draws.
        let place = state
            .service
            .network_place(NetworkTab::Map, &state.config, tx);
        return Some((StatusCode::OK, Box::pin(place).await));
    }
    if let Target::Network { tab } = target {
        let place = state.service.network_place(*tab, &state.config, tx);
        return Some((StatusCode::OK, Box::pin(place).await));
    }
    if let Target::Checks { group } = target {
        let screen = state.service.check_list_screen(tx, group.as_deref()).await;
        return Some((StatusCode::OK, screen));
    }
    if let Target::Code { tab, q } = target {
        return state
            .service
            .code_place(*tab, q.as_deref(), tx)
            .await
            .map(|screen| (StatusCode::OK, screen));
    }
    if let Target::Programs = target {
        // What the reader reads it on is in the request, not here: `/get`
        // and `POST /api/v1/ui/open` ask with it.
        let shell = state.server.shell;
        let screen = state.service.programs_screen(tx, None, shell).await;
        return Some((StatusCode::OK, screen));
    }
    if let Target::Project { project } = target {
        return Some(match state.service.project_screen(project, tx).await {
            Some(screen) => (StatusCode::OK, screen),
            None => (
                StatusCode::NOT_FOUND,
                paapeos_app::screens::projects::not_found(tx, project),
            ),
        });
    }
    if let Target::Notifications = target {
        let subject = caller
            .subject()
            .unwrap_or_else(paapeos_core::access::Subject::nobody);
        let waiting = state.auth.waiting_for(caller.principal.as_ref()).await;
        let screen = state
            .service
            .notifications_screen(tx, &subject, &waiting)
            .await;
        return Some(screen.map_or_else(
            || {
                let (status, key) = if caller.is_person() {
                    (StatusCode::NOT_FOUND, "notices.off")
                } else {
                    (StatusCode::UNAUTHORIZED, "notices.sign_in")
                };
                (
                    status,
                    refused_screen(tx.t("shell.notifications"), tx.t(key)),
                )
            },
            |screen| (StatusCode::OK, screen),
        ));
    }
    if let Some(answer) = media_place(state, tx, target).await {
        return Some(answer);
    }
    if let Target::NetworkFirewall { source } = target {
        return Some(
            match state.service.network_firewall_screen(source, tx).await {
                Some(screen) => (StatusCode::OK, screen),
                None => (
                    StatusCode::NOT_FOUND,
                    paapeos_app::screens::network::firewall::not_found(tx),
                ),
            },
        );
    }
    if let Target::NetworkAccess { source } = target {
        return Some(
            match state.service.network_access_screen(source, tx).await {
                Some(screen) => (StatusCode::OK, screen),
                None => (
                    StatusCode::NOT_FOUND,
                    paapeos_app::screens::network::access::not_found(tx),
                ),
            },
        );
    }
    if let Target::NetworkFilter { source } = target {
        return Some(
            match state.service.network_filter_screen(source, tx).await {
                Some(screen) => (StatusCode::OK, screen),
                None => (
                    StatusCode::NOT_FOUND,
                    paapeos_app::screens::network::not_found(tx),
                ),
            },
        );
    }
    if let Some(answer) = household_place(state, tx, target).await {
        return Some(answer);
    }
    if let Target::AppScreen { app, screen, item } = target {
        // On the heap: what asks for any place holds the largest of them.
        return Box::pin(app_place(state, tx, (app, screen, item.as_deref()))).await;
    }
    let Some(pool) = state.pool() else {
        // Like a module's page: what is missing, not an error.
        let status = match target {
            Target::Task { .. } => StatusCode::NOT_FOUND,
            _ => StatusCode::OK,
        };
        return Some((status, screens::overview(tx, &PoolOverview::off(now))));
    };
    Some(match target {
        Target::Task { task } => match TaskPage::load(pool, *task, now).await {
            Ok(page) => (StatusCode::OK, screens::task(tx, &page)),
            Err(error) => {
                let status = match error.kind() {
                    Some(PoolRefusalKind::NotFound) => StatusCode::NOT_FOUND,
                    Some(kind) => crate::controllers::pool::status_of(kind),
                    None => StatusCode::SERVICE_UNAVAILABLE,
                };
                (status, screens::task_failed(tx, *task, &error))
            }
        },
        Target::EnrolmentForm => (
            form_status(caller),
            screens::enrolment_form(
                tx,
                pool.settings().enrolment_ttl_seconds,
                &FormState::default(),
            ),
        ),
        Target::TaskForm => {
            let profiles: Vec<String> = pool.settings().profiles.keys().cloned().collect();
            let mut values = forms::task::defaults();
            let key = crate::auth::random_hex::<32>().ok()?;
            values.insert(forms::task::KEY.into(), key);
            (
                form_status(caller),
                screens::task_form(tx, &profiles, &FormState::new(values)),
            )
        }
        _ => return None,
    })
}

/// A screen of an app's own (ADR 87). `None`, as a place this build does not
/// know, for an app the reader does not see, one that is not there and a
/// widget that is no screen: which of them is not said (ADR 22).
async fn app_place(
    state: &Shared,
    tx: &paapeos_app::screens::Texts<'_>,
    place: (&str, &str, Option<&str>),
) -> Option<(StatusCode, Screen)> {
    use paapeos_app::apps::AppError;
    use paapeos_core::api::apps::AppRefusalKind;
    let (status, why) = match state
        .service
        .installed_apps()?
        .place_screen(place, tx)
        .await
    {
        Ok(screen) => return Some((StatusCode::OK, screen)),
        Err(AppError::Refused(refused)) => match refused.kind {
            AppRefusalKind::NotFound | AppRefusalKind::Off => return None,
            kind => (crate::controllers::apps::status_of(kind), refused.message),
        },
        Err(AppError::Unavailable(why)) => (StatusCode::SERVICE_UNAVAILABLE, why),
    };
    let mut screen = refused_screen(tx.t("nav.apps"), tx.t("apps.place_failed"));
    for block in &mut screen.blocks {
        if let paapeos_core::presentation::ui::Block::Notice { title, detail, .. } = block {
            title.clear();
            *detail = Some(why.clone());
        }
    }
    Some((status, screen))
}

/// `GET /apps/{id}/screens/{widget}?item=`: a screen of an app's own.
pub(crate) async fn app_screen(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path((app, screen)): Path<(String, String)>,
    axum::extract::Query(query): axum::extract::Query<crate::controllers::apps::ItemQuery>,
) -> Response {
    let cx = state.ctx(&headers, &caller, None);
    let asker = caller.asker();
    let tx = state.texts_as(cx.lang, &asker);
    let target = Target::AppScreen {
        app,
        screen,
        item: query.item,
    };
    match place_screen(&state, &caller, &tx, &target).await {
        Some((status, screen)) => (status, page(render::screen(&cx, &screen))).into_response(),
        None => (StatusCode::NOT_FOUND, page(views::not_found(&cx))).into_response(),
    }
}

/// `GET /studio/{part}`: one part of the Studio (ADR 29), with its details.
pub(crate) async fn studio_part(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(part): Path<String>,
) -> Response {
    let cx = state.ctx(&headers, &caller, None);
    let Some(part) = paapeos_core::studio::StudioPart::from_slug(&part) else {
        return (StatusCode::NOT_FOUND, page(views::not_found(&cx))).into_response();
    };
    place_page(&state, &caller, &cx, &Target::Studio { part }, false).await
}

/// A screen that says why a place could not be shown.
fn refused_screen(title: String, message: String) -> Screen {
    Screen {
        module: Module::Apps,
        title: title.clone(),
        blocks: vec![paapeos_core::presentation::ui::Block::Notice {
            title,
            tone: paapeos_core::presentation::ui::Tone::Failed,
            text: message,
            detail: None,
            code: None,
        }],
    }
}

/// The places of the packages and images (ADR 91).
async fn packages_place(
    state: &Shared,
    tx: &paapeos_app::screens::Texts<'_>,
    target: &Target,
) -> (StatusCode, Screen) {
    use paapeos_app::screens::packages as screens;
    let screen = match target {
        Target::PackageWays {
            repository,
            package,
        } => {
            let ways = state.service.package_ways(repository, package.as_deref());
            ways.await.map(|ways| screens::ways(tx, &ways))
        }
        Target::Packages {
            repository: Some(repository),
            package,
        } => {
            let held = state.service.package_repository(repository).await;
            held.and_then(|held| match package {
                Some(package) => screens::package(tx, &held, package),
                None => Some(screens::repository(tx, &held)),
            })
        }
        _ => Some(screens::packages(tx, &state.service.packages().await)),
    };
    match screen {
        Some(screen) => (StatusCode::OK, screen),
        None => (StatusCode::NOT_FOUND, screens::not_found(tx)),
    }
}

/// The places of films and series (ADR 64), each built for the asker of
/// `tx` by its use case; `None` for any other place.
async fn media_place(
    state: &Shared,
    tx: &paapeos_app::screens::Texts<'_>,
    target: &Target,
) -> Option<(StatusCode, Screen)> {
    use paapeos_app::media_page::MediaPlace;
    let (place, screen) = match target {
        Target::MediaHome => state.service.media_home_screen(tx).await,
        Target::MediaLibrary {
            source,
            library,
            offset,
        } => {
            state
                .service
                .media_library_screen(tx, source, library, offset.unwrap_or(0))
                .await
        }
        Target::MediaTitle { source, item } => {
            state.service.media_title_screen(tx, source, item).await
        }
        Target::MediaRequests => state.service.media_requests_screen(tx).await,
        Target::MediaAsk { q } => state.service.media_ask_screen(tx, q.as_deref()).await,
        Target::MediaWanted { source, item } => {
            state.service.media_wanted_screen(tx, source, item).await
        }
        _ => return None,
    };
    let status = match place {
        MediaPlace::Shown => StatusCode::OK,
        MediaPlace::Refused => StatusCode::FORBIDDEN,
        MediaPlace::Unknown => StatusCode::NOT_FOUND,
        MediaPlace::Silent => StatusCode::BAD_GATEWAY,
    };
    Some((status, screen))
}

/// `GET /media/titles`: films and series (ADR 64).
pub(crate) async fn media_titles(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    let cx = state.ctx(&headers, &caller, None);
    place_page(&state, &caller, &cx, &Target::MediaHome, false).await
}

/// `?offset=` of a library's page.
#[derive(serde::Deserialize)]
pub(crate) struct LibraryQuery {
    #[serde(default)]
    offset: Option<usize>,
}

/// `GET /media/titles/{source}/{library}?offset=`: one library.
pub(crate) async fn media_library(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path((source, library)): Path<(String, String)>,
    axum::extract::Query(query): axum::extract::Query<LibraryQuery>,
) -> Response {
    let cx = state.ctx(&headers, &caller, None);
    let target = Target::MediaLibrary {
        source,
        library,
        offset: query.offset,
    };
    place_page(&state, &caller, &cx, &target, false).await
}

/// `GET /media/title/{source}/{item}`: one film, series, season or episode.
pub(crate) async fn media_title(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path((source, item)): Path<(String, String)>,
) -> Response {
    let cx = state.ctx(&headers, &caller, None);
    let target = Target::MediaTitle { source, item };
    place_page(&state, &caller, &cx, &target, false).await
}

/// `GET /media/requests`: what was asked for, followed. It holds a form, so
/// it does not reload by itself.
pub(crate) async fn media_requests(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    let cx = state.ctx(&headers, &caller, None);
    place_page(&state, &caller, &cx, &Target::MediaRequests, true).await
}

/// `?q=` of the search over films and series.
#[derive(serde::Deserialize)]
pub(crate) struct AskQuery {
    #[serde(default)]
    q: Option<String>,
}

/// `GET /media/ask?q=`: what the house has and what can be asked for.
pub(crate) async fn media_ask(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    axum::extract::Query(query): axum::extract::Query<AskQuery>,
) -> Response {
    let cx = state.ctx(&headers, &caller, None);
    let target = Target::MediaAsk { q: query.q };
    place_page(&state, &caller, &cx, &target, true).await
}

/// `GET /media/ask/{source}/{item}`: one title to ask for, with what can be
/// chosen of it.
pub(crate) async fn media_wanted(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path((source, item)): Path<(String, String)>,
) -> Response {
    let cx = state.ctx(&headers, &caller, None);
    let target = Target::MediaWanted { source, item };
    place_page(&state, &caller, &cx, &target, true).await
}

/// The places of the household and of the outbox (ADR 32), each built for
/// the asker of `tx` by its use case; `None` for any other place.
async fn household_place(
    state: &Shared,
    tx: &paapeos_app::screens::Texts<'_>,
    target: &Target,
) -> Option<(StatusCode, Screen)> {
    use paapeos_core::study::{CardId, DeckId};
    let study_status = |kind: paapeos_core::study::StudyRefusalKind| match kind {
        paapeos_core::study::StudyRefusalKind::Anonymous => StatusCode::UNAUTHORIZED,
        paapeos_core::study::StudyRefusalKind::NotFound => StatusCode::NOT_FOUND,
        paapeos_core::study::StudyRefusalKind::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
        _ => StatusCode::BAD_REQUEST,
    };
    if let Some(answer) = state.service.files_place_screen(tx, target).await {
        return Some(match answer {
            Ok(screen) => (StatusCode::OK, screen),
            Err(refused) => (
                crate::controllers::files::status_of(refused.kind),
                refused_screen(tx.t("files.title"), refused.message),
            ),
        });
    }
    Some(match target {
        Target::Conversation {
            inbox,
            conversation,
        } => match state
            .service
            .conversation_screen(tx, inbox, conversation)
            .await
        {
            Ok(screen) => (StatusCode::OK, screen),
            Err(refused) => (
                crate::controllers::messages::status_of(refused.kind),
                refused_screen(tx.t("messages.title"), refused.message),
            ),
        },
        Target::StudyDeck { deck } => {
            match state.service.study_deck_screen(tx, DeckId(*deck)).await {
                Ok(screen) => (StatusCode::OK, screen),
                Err(refused) => (
                    study_status(refused.kind),
                    refused_screen(tx.t("study.title"), refused.message),
                ),
            }
        }
        Target::StudyDeckManage { deck } => {
            match state
                .service
                .study_deck_manage_screen(tx, DeckId(*deck))
                .await
            {
                Ok(screen) => (StatusCode::OK, screen),
                Err(refused) => (
                    study_status(refused.kind),
                    refused_screen(tx.t("study.title"), refused.message),
                ),
            }
        }
        Target::StudyCard { deck, card } => {
            match state
                .service
                .study_card_screen(tx, DeckId(*deck), CardId(*card))
                .await
            {
                Ok(screen) => (StatusCode::OK, screen),
                Err(refused) => (
                    study_status(refused.kind),
                    refused_screen(tx.t("study.title"), refused.message),
                ),
            }
        }
        Target::StudyReview { deck, card } => match state
            .service
            .study_review_screen(tx, DeckId(*deck), card.map(CardId))
            .await
        {
            Ok(screen) => (StatusCode::OK, screen),
            Err(refused) => (
                study_status(refused.kind),
                refused_screen(tx.t("study.title"), refused.message),
            ),
        },
        Target::GameLibrary {
            search,
            platform,
            favourites,
            playable,
            offset,
        } => {
            let query = GameQuery {
                search: search.clone(),
                platform: platform.clone(),
                favourites: *favourites,
                playable: *playable,
                offset: offset.unwrap_or(0),
                limit: None,
            };
            let title = tx.t("games.library");
            let (found, sends) = futures::future::join(
                state.service.browse_games_for(tx.asker, query.clone()),
                state.service.sends_games(tx.asker, None),
            )
            .await;
            match found {
                Some(Ok(view)) => (
                    StatusCode::OK,
                    paapeos_app::screens::games::games_library(tx, &view, &query, sends),
                ),
                Some(Err(why)) => (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    refused_screen(title, why.to_string()),
                ),
                // As for a section they do not see (ADR 22).
                None => (
                    StatusCode::NOT_FOUND,
                    refused_screen(title, tx.t("games.not_shown")),
                ),
            }
        }
        Target::Converter { converter } => {
            let shown = state.service.converters_for(tx.asker).await;
            let entry = shown
                .into_iter()
                .flat_map(|view| view.converters)
                .find(|entry| entry.id == *converter);
            match entry {
                Some(entry) => (
                    StatusCode::OK,
                    paapeos_app::screens::games::converter(tx, &entry),
                ),
                None => (
                    StatusCode::NOT_FOUND,
                    refused_screen(tx.t("games.consoles"), tx.t("games.converter.not_shown")),
                ),
            }
        }
        Target::GameSend { source, game, app } => {
            match state
                .service
                .game_send_page(tx.asker, source, *game, *app)
                .await
            {
                Ok(found) => (
                    StatusCode::OK,
                    paapeos_app::screens::games::game_send(tx, &found),
                ),
                Err((kind, why)) => (
                    StatusCode::from_u16(kind.status())
                        .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
                    refused_screen(tx.t("games.title"), why),
                ),
            }
        }
        Target::GamePlay { game, computer } => {
            match state
                .service
                .play_page(tx.asker, game, computer.as_deref(), tx.lang)
                .await
            {
                Ok(found) => (
                    StatusCode::OK,
                    paapeos_app::screens::games::game_play(tx, &found),
                ),
                Err((kind, why)) => (
                    StatusCode::from_u16(kind.status())
                        .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
                    refused_screen(tx.t("games.title"), why),
                ),
            }
        }
        Target::Outbox { state: filter } => {
            match state.service.outbox_screen(tx, filter.as_deref()).await {
                Ok(screen) => (StatusCode::OK, screen),
                Err(error) => (
                    StatusCode::BAD_REQUEST,
                    refused_screen(tx.t("outbox.title"), error.to_string()),
                ),
            }
        }
        _ => return None,
    })
}

/// `?path=&offset=` of a place of files.
#[derive(serde::Deserialize)]
pub(crate) struct FilesQuery {
    #[serde(default)]
    path: String,
    #[serde(default)]
    offset: Option<usize>,
}

/// `GET /files/{source}?path=`: a folder or a file of the caller's source
/// (ADR 36).
pub(crate) async fn files_place(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(source): Path<String>,
    axum::extract::Query(query): axum::extract::Query<FilesQuery>,
) -> Response {
    let cx = state.ctx(&headers, &caller, None);
    let Ok(path) = paapeos_core::files::RelPath::parse(&query.path) else {
        return (StatusCode::NOT_FOUND, page(views::not_found(&cx))).into_response();
    };
    let target = match query.offset {
        Some(offset) => Target::Folder {
            source,
            path,
            offset: Some(offset),
        },
        None => Target::File { source, path },
    };
    place_page(&state, &caller, &cx, &target, false).await
}

/// `GET /files/search?q=`: what a search by name found, in one source when
/// `source` names it.
pub(crate) async fn files_search(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    axum::extract::Query(query): axum::extract::Query<crate::controllers::files::SearchQuery>,
) -> Response {
    let cx = state.ctx(&headers, &caller, Some(Module::Apps));
    let target = Target::FileSearch {
        q: query.q,
        source: query.source.filter(|source| !source.is_empty()),
    };
    place_page(&state, &caller, &cx, &target, false).await
}

/// `?conversation=` of a conversation's page.
#[derive(serde::Deserialize)]
pub(crate) struct ConversationQuery {
    conversation: String,
}

/// `GET /messages/{inbox}/thread?conversation=`: one conversation of the
/// caller's own inbox, with its buttons (ADR 32).
pub(crate) async fn conversation(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(inbox): Path<String>,
    axum::extract::Query(query): axum::extract::Query<ConversationQuery>,
) -> Response {
    let cx = state.ctx(&headers, &caller, None);
    let target = Target::Conversation {
        inbox,
        conversation: query.conversation,
    };
    place_page(&state, &caller, &cx, &target, false).await
}

/// `GET /study/decks/{deck}`: one of the caller's decks (ADR 32).
pub(crate) async fn study_deck(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(deck): Path<String>,
) -> Response {
    let cx = state.ctx(&headers, &caller, None);
    let Ok(deck) = deck.parse::<u64>() else {
        return (StatusCode::NOT_FOUND, page(views::not_found(&cx))).into_response();
    };
    place_page(&state, &caller, &cx, &Target::StudyDeck { deck }, false).await
}

/// `GET /study/decks/{deck}/manage`: the menu of one of the caller's decks
/// (ADR 32).
pub(crate) async fn study_deck_manage(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(deck): Path<String>,
) -> Response {
    let cx = state.ctx(&headers, &caller, None);
    let Ok(deck) = deck.parse::<u64>() else {
        return (StatusCode::NOT_FOUND, page(views::not_found(&cx))).into_response();
    };
    place_page(
        &state,
        &caller,
        &cx,
        &Target::StudyDeckManage { deck },
        false,
    )
    .await
}

/// `GET /study/decks/{deck}/cards/{card}`: one card of the caller's deck
/// (ADR 32).
pub(crate) async fn study_card(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path((deck, card)): Path<(String, String)>,
) -> Response {
    let cx = state.ctx(&headers, &caller, None);
    let (Ok(deck), Ok(card)) = (deck.parse::<u64>(), card.parse::<u64>()) else {
        return (StatusCode::NOT_FOUND, page(views::not_found(&cx))).into_response();
    };
    place_page(
        &state,
        &caller,
        &cx,
        &Target::StudyCard { deck, card },
        false,
    )
    .await
}

/// `?card=` of a review's page.
#[derive(serde::Deserialize)]
pub(crate) struct ReviewQuery {
    #[serde(default)]
    card: Option<u64>,
}

/// `GET /study/decks/{deck}/review?card=`: one step of a review (ADR 32).
pub(crate) async fn study_review(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(deck): Path<String>,
    axum::extract::Query(query): axum::extract::Query<ReviewQuery>,
) -> Response {
    let cx = state.ctx(&headers, &caller, None);
    let Ok(deck) = deck.parse::<u64>() else {
        return (StatusCode::NOT_FOUND, page(views::not_found(&cx))).into_response();
    };
    let target = Target::StudyReview {
        deck,
        card: query.card,
    };
    place_page(&state, &caller, &cx, &target, false).await
}

/// `?state=` of the outbox's page.
#[derive(serde::Deserialize)]
pub(crate) struct OutboxQuery {
    #[serde(default)]
    state: Option<String>,
}

/// `GET /notifications`: the caller's own, and what they choose to be told of
/// (ADR 63). It holds a form, so it does not reload by itself.
pub(crate) async fn notifications(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    let cx = state.ctx(&headers, &caller, None);
    place_page(&state, &caller, &cx, &Target::Notifications, true).await
}

/// `GET /outbox?state=`: the outbox (ADR 32).
pub(crate) async fn outbox(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    axum::extract::Query(query): axum::extract::Query<OutboxQuery>,
) -> Response {
    let cx = state.ctx(&headers, &caller, Some(Module::Services));
    let target = Target::Outbox { state: query.state };
    place_page(&state, &caller, &cx, &target, false).await
}

/// `GET /games/library`: what a search of the game libraries found (ADR 50).
pub(crate) async fn games_library(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    axum::extract::Query(query): axum::extract::Query<GameQuery>,
) -> Response {
    let cx = state.ctx(&headers, &caller, Some(Module::Apps));
    let target = Target::GameLibrary {
        search: query.search,
        platform: query.platform,
        favourites: query.favourites,
        playable: query.playable,
        offset: (query.offset > 0).then_some(query.offset),
    };
    place_page(&state, &caller, &cx, &target, false).await
}

/// What to play, of `?source=`.
#[derive(serde::Deserialize)]
pub(crate) struct SendQuery {
    #[serde(default)]
    source: String,
    #[serde(default)]
    game: Option<u64>,
    #[serde(default)]
    app: Option<usize>,
}

/// `GET /games/send?source=&game=&app=`: one thing to play, here or on a
/// television of the house (ADR 50).
pub(crate) async fn games_send(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    axum::extract::Query(query): axum::extract::Query<SendQuery>,
) -> Response {
    let cx = state.ctx(&headers, &caller, Some(Module::Apps));
    let target = Target::GameSend {
        source: query.source,
        game: query.game,
        app: query.app,
    };
    place_page(&state, &caller, &cx, &target, false).await
}

/// Which game to play, of `?game=`.
#[derive(serde::Deserialize)]
pub(crate) struct PlayQuery {
    #[serde(default)]
    game: String,
    #[serde(default)]
    computer: Option<String>,
}

/// `GET /games/play?game=&computer=`: one game of the gaming computers, the
/// computer it is played on and why (ADR 50).
pub(crate) async fn games_play(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    axum::extract::Query(query): axum::extract::Query<PlayQuery>,
) -> Response {
    let cx = state.ctx(&headers, &caller, Some(Module::Apps));
    let target = Target::GamePlay {
        game: query.game,
        computer: query.computer,
    };
    place_page(&state, &caller, &cx, &target, false).await
}

/// `GET /games/converters/{id}`: one video converter and its settings
/// (ADR 61).
pub(crate) async fn games_converter(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(converter): Path<String>,
) -> Response {
    let cx = state.ctx(&headers, &caller, Some(Module::Apps));
    place_page(
        &state,
        &caller,
        &cx,
        &Target::Converter { converter },
        false,
    )
    .await
}

/// `GET /pool/tasks/{id}`: one task of the pool.
pub(crate) async fn pool_task(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let cx = state.ctx(&headers, &caller, Some(Module::Pool));
    let Ok(id) = id.parse::<u64>().map(TaskId) else {
        return (StatusCode::NOT_FOUND, page(views::not_found(&cx))).into_response();
    };
    place_page(&state, &caller, &cx, &Target::Task { task: id }, false).await
}

/// `GET /security`: who may reach each service (ADR 33).
pub(crate) async fn security(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    show(&state, &headers, &caller, Module::Security).await
}

/// `GET /security/services/{id}`: one service's reach.
pub(crate) async fn security_service(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let cx = state.ctx(&headers, &caller, Some(Module::Security));
    crate::controllers::api::read_again(&state, Module::Security);
    place_page(
        &state,
        &caller,
        &cx,
        &Target::SecurityService { service: id },
        true,
    )
    .await
}

/// `GET /network/filters/{id}`: one DNS filter in detail.
pub(crate) async fn network_filter(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let cx = state.ctx(&headers, &caller, Some(Module::Network));
    place_page(
        &state,
        &caller,
        &cx,
        &Target::NetworkFilter { source: id },
        false,
    )
    .await
}

/// `GET /projects`: the projects (ADR 37), at the address they kept.
pub(crate) async fn projects(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    code_page(&state, &caller, &headers, CodeTab::Projects, None).await
}

/// `GET /projects/{service}/{owner}/{name}`: one project.
pub(crate) async fn project(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path((service, owner, name)): Path<(String, String, String)>,
) -> Response {
    let cx = state.ctx(&headers, &caller, None);
    let project = format!("{service}/{owner}/{name}");
    place_page(&state, &caller, &cx, &Target::Project { project }, false).await
}

/// `GET /packages`: packages and images (ADR 91).
pub(crate) async fn packages(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    let cx = state.ctx(&headers, &caller, Some(Module::Infra));
    let target = Target::Packages {
        repository: None,
        package: None,
    };
    place_page(&state, &caller, &cx, &target, false).await
}

/// `GET /packages/{repository}?package=`: one repository, or one thing of it.
pub(crate) async fn package_repository(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(repository): Path<String>,
    axum::extract::Query(query): axum::extract::Query<super::packages::WaysQuery>,
) -> Response {
    let cx = state.ctx(&headers, &caller, Some(Module::Infra));
    let target = Target::Packages {
        repository: Some(repository),
        package: query.package,
    };
    place_page(&state, &caller, &cx, &target, false).await
}

/// `GET /packages/{repository}/use?package=`: the lines of a device.
pub(crate) async fn package_ways(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(repository): Path<String>,
    axum::extract::Query(query): axum::extract::Query<super::packages::WaysQuery>,
) -> Response {
    let cx = state.ctx(&headers, &caller, Some(Module::Infra));
    let target = Target::PackageWays {
        repository,
        package: query.package,
    };
    place_page(&state, &caller, &cx, &target, false).await
}

/// `GET /updates`: updates of the lab (ADR 34).
pub(crate) async fn updates(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    let cx = state.ctx(&headers, &caller, Some(Module::Infra));
    let tx = state.texts(cx.lang, caller.principal.as_ref());
    let screen = state.service.updates_screen(&tx).await;
    page(render::screen(&cx, &screen)).into_response()
}

/// `GET /updates/items/{item}`: one item of updates.
pub(crate) async fn updates_item(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(item): Path<String>,
) -> Response {
    let cx = state.ctx(&headers, &caller, Some(Module::Infra));
    place_page(&state, &caller, &cx, &Target::UpdatesItem { item }, false).await
}

/// The measure of a machine that is asked for.
#[derive(serde::Deserialize)]
pub(crate) struct MeasureQuery {
    measure: Option<String>,
}

/// `GET /infra/machines/{name}?measure=`: one machine and what fills it.
pub(crate) async fn machine(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(machine): Path<String>,
    axum::extract::Query(query): axum::extract::Query<MeasureQuery>,
) -> Response {
    let cx = state.ctx(&headers, &caller, Some(Module::Infra));
    let target = Target::Machine {
        machine,
        measure: query.measure,
    };
    place_page(&state, &caller, &cx, &target, false).await
}

/// `GET /network/firewalls/{id}`: one firewall, read only.
pub(crate) async fn network_firewall(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let cx = state.ctx(&headers, &caller, Some(Module::Network));
    place_page(
        &state,
        &caller,
        &cx,
        &Target::NetworkFirewall { source: id },
        false,
    )
    .await
}

/// `GET /network/access/{id}`: one way into the lab from outside.
pub(crate) async fn network_access(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let cx = state.ctx(&headers, &caller, Some(Module::Network));
    place_page(
        &state,
        &caller,
        &cx,
        &Target::NetworkAccess { source: id },
        true,
    )
    .await
}

/// A place's screen as a page; `still` for a form, which the automatic
/// refresh must not reload.
async fn place_page(
    state: &Shared,
    caller: &Caller,
    cx: &crate::views::Ctx<'_>,
    target: &Target,
    still: bool,
) -> Response {
    let asker = caller.asker();
    let tx = state.texts_as(cx.lang, &asker);
    match place_screen(state, caller, &tx, target).await {
        Some((status, screen)) if still => {
            (status, page(render::still_screen(cx, &screen))).into_response()
        }
        Some((status, screen)) => (status, page(render::screen(cx, &screen))).into_response(),
        None => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

/// The status of a form's page: a refusal for a caller who may not use it.
fn form_status(caller: &Caller) -> StatusCode {
    let operates = caller
        .principal
        .as_ref()
        .is_some_and(|principal| principal.role.may_act());
    if operates {
        StatusCode::OK
    } else {
        StatusCode::FORBIDDEN
    }
}

/// `GET /pool/enrol`: the form that creates an enrolment token.
pub(crate) async fn pool_enrol(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    let cx = state.ctx(&headers, &caller, Some(Module::Pool));
    place_page(&state, &caller, &cx, &Target::EnrolmentForm, true).await
}

/// `GET /pool/phone`: the page a phone's enrolment code opens. The server
/// never sees the token here: it is in the address's fragment, which the
/// page's script puts into the line. Nothing is spent or checked, so the
/// page is the same for everyone.
pub(crate) async fn pool_phone(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    let cx = state.ctx(&headers, &caller, None);
    let public = state.server.public_base().ok().flatten();
    let server = server_url(&headers, public.as_deref());
    let url = server.as_deref().unwrap_or(screens::SERVER_PLACEHOLDER);
    let token = Action::Install {
        token: views::TOKEN_PLACEHOLDER,
    };
    // Why there is no script is for operators, not for a public page.
    let scripts = match state.pool().and_then(|pool| pool.installers()) {
        Some(installers) => installers.scripts().await.ok(),
        None => None,
    };
    let text = match scripts {
        Some(scripts) => line(System::Android, url, &scripts, token),
        None => format!(
            "PAAPEOS_ENROLMENT_TOKEN={} ./paapeos-agent install --url {}",
            sh_quote(views::TOKEN_PLACEHOLDER),
            sh_quote(url)
        ),
    };
    let view = views::PhoneView {
        line: &text,
        by_hand: !text.starts_with(' '),
        plain_http: url.starts_with("http://"),
    };
    page(views::pool_phone(&cx, &view)).into_response()
}

/// `GET /pool/tasks/new`: the form that submits a task, with a new
/// idempotency key.
pub(crate) async fn pool_task_form(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    let cx = state.ctx(&headers, &caller, Some(Module::Pool));
    place_page(&state, &caller, &cx, &Target::TaskForm, true).await
}

/// The answer to a member who asks for a page that is not theirs (403).
pub(crate) fn not_yours(state: &Shared, caller: &Caller, headers: &HeaderMap) -> Response {
    let cx = state.ctx(headers, caller, None);
    let home = crate::home_of(state, caller);
    (
        StatusCode::FORBIDDEN,
        page(gate_view::not_yours(&cx, &home)),
    )
        .into_response()
}

/// The answer to a form whose token is no longer good (403), with the way
/// back to the page that holds it.
pub(crate) fn expired(
    state: &Shared,
    caller: &Caller,
    headers: &HeaderMap,
    back: &str,
) -> Response {
    let cx = state.ctx(headers, caller, None);
    (StatusCode::FORBIDDEN, page(gate_view::expired(&cx, back))).into_response()
}

/// Sets a preference cookie and returns to the page the person was on.
fn remember(headers: &HeaderMap, cookie: String) -> Response {
    let back = headers
        .get(header::REFERER)
        .and_then(|value| value.to_str().ok())
        .map(local_path)
        .unwrap_or_else(|| "/".to_string());
    ([(header::SET_COOKIE, cookie)], Redirect::to(&back)).into_response()
}

/// Remembers the chosen language and returns to the page the person was on.
pub(crate) async fn set_lang(Path(code): Path<String>, headers: HeaderMap) -> Response {
    let Some(lang) = Lang::parse(&code) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    remember(&headers, prefs::cookie(LANG_COOKIE, lang.code()))
}

/// Remembers the chosen theme: `auto`, `light` or `dark`.
pub(crate) async fn set_theme(Path(slug): Path<String>, headers: HeaderMap) -> Response {
    let Some(theme) = Theme::parse(&slug) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    remember(&headers, prefs::cookie(THEME_COOKIE, theme.slug()))
}

/// Turns the automatic refresh `on` or `off` for this browser.
pub(crate) async fn set_refresh(Path(state): Path<String>, headers: HeaderMap) -> Response {
    match state.as_str() {
        "on" | "off" => remember(&headers, prefs::cookie(REFRESH_COOKIE, &state)),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

/// What the installed app shows when the server cannot be reached. The
/// service worker keeps a copy; it names nothing about the installation.
pub(crate) async fn offline(State(state): State<Shared>, headers: HeaderMap) -> Response {
    let nobody = Caller::nobody(AuthMode::Token);
    let cx = state.ctx(&headers, &nobody, None);
    page(gate_view::offline(&cx))
}

/// Any address no route answers: a page for people, JSON for clients.
pub(crate) async fn not_found(
    State(state): State<Shared>,
    caller: Option<Extension<Caller>>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    let path = uri.path();
    let wants_json = path.starts_with("/api/")
        || path == "/mcp"
        || headers
            .get(header::ACCEPT)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|accept| accept.contains("json") && !accept.contains("html"));
    if wants_json {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "not_found", "path": path })),
        )
            .into_response();
    }
    let nobody;
    let caller = match &caller {
        Some(Extension(caller)) => caller,
        None => {
            nobody = Caller::nobody(AuthMode::Token);
            &nobody
        }
    };
    // No route: nothing before this looked up the reader's theme.
    let cx = views::Ctx {
        look: crate::shell::look_of(&state, caller).await,
        ..state.ctx(&headers, caller, None)
    };
    (StatusCode::NOT_FOUND, page(views::not_found(&cx))).into_response()
}

/// Only the path of the referring page is kept, so the redirect stays on this site.
fn local_path(referer: &str) -> String {
    let after_scheme = referer
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(referer);
    match after_scheme.find('/') {
        Some(index) => crate::safe_local_path(&after_scheme[index..]),
        None => "/".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redirects_never_leave_the_site() {
        assert_eq!(local_path("http://a.test/infra"), "/infra");
        assert_eq!(local_path("http://a.test"), "/");
        assert_eq!(local_path("http://a.test//evil.test"), "/");
        assert_eq!(local_path("nonsense"), "/");
        assert_eq!(local_path("http://a.test/\\evil.test"), "/");
        assert_eq!(local_path("http://a.test/\tevil.test"), "/");
        assert_eq!(local_path("http://a.test/a\\..\\b"), "/");
    }
}
