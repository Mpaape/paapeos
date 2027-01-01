//! The route catalog: every route the server answers is declared here, once.
//! The router is built from it, `/api/v1/routes` serves it, and the context
//! for agents lists it, so the three cannot drift apart.

use crate::controllers::{
    actions, api, applications, apps, catalog, comms, contract, credentials, device, files,
    files_write, forward_auth, games, gaming, home, install, mcp, media_catalog, media_requests,
    media_subtitles, media_titles, media_watch, messages, network, openid, packages, pages,
    password, personal, pool, projects, reports, second_factor, security, session, settings_pages,
    sso, study, system, topology, updates, workloads,
};
use crate::shell;
use crate::Shared;
use axum::routing::{delete, get, post, put, MethodRouter};
use paapeos_app::openid::paths;
use paapeos_core::media_catalog::valid_id;
use paapeos_core::model::Module;
use paapeos_core::presentation::ui::Target;
use paapeos_core::shell::launcher::{CodeTab, NetworkTab};
use serde_json::{json, Value};

/// What a route is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// An HTML page for people.
    Page,
    /// JSON (or Markdown) for clients and agents; one route carries out an action.
    Api,
    /// The Model Context Protocol endpoint.
    Mcp,
    /// What the server needs for itself.
    System,
}

impl Kind {
    /// The name `/api/v1/routes` uses for it: `page`, `api`, `mcp` or `system`.
    pub fn slug(self) -> &'static str {
        match self {
            Kind::Page => "page",
            Kind::Api => "api",
            Kind::Mcp => "mcp",
            Kind::System => "system",
        }
    }
}

/// Who may call a route. See `docs/reference/api.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// Anyone, in every mode: the liveness probe, the interface's files,
    /// signing in, and the reader's preferences.
    Public,
    /// Anyone in open mode; a token or a session in token mode.
    Read,
    /// A token or a session in every mode. The action itself checks the role.
    Act,
    /// A machine of the pool, with its own credential (ADR 10). The route
    /// only ever concerns that machine.
    Machine,
    /// An installed app, with the secret it shares with the server
    /// (ADR 14). The use case decides what the app may read.
    App,
}

impl Access {
    /// The name `/api/v1/routes` uses for it: `public`, `read`, `act`,
    /// `machine` or `app`.
    pub fn slug(self) -> &'static str {
        match self {
            Access::Public => "public",
            Access::Read => "read",
            Access::Act => "act",
            Access::Machine => "machine",
            Access::App => "app",
        }
    }
}

/// One entry of the catalog.
pub struct Route {
    /// The HTTP method, such as `"GET"`.
    pub method: &'static str,
    /// The path, in axum's syntax (`/api/v1/ui/{module}`).
    pub path: &'static str,
    /// What the route is for.
    pub kind: Kind,
    /// Who may call it.
    pub access: Access,
    /// One line on what it answers.
    pub summary: &'static str,
    /// Whether a member (ADR 22) may call it. Every other route answers a
    /// member `403`, whatever its access: a new route is closed to members
    /// until it says otherwise, and its use case then shows a member only
    /// what is shown to members.
    pub members: bool,
    /// When the route is on its way out of the contract (ADR 21).
    pub deprecated: Option<Deprecation>,
    pub(crate) handler: fn() -> MethodRouter<Shared>,
}

impl Route {
    const fn with(self, access: Access) -> Route {
        Route { access, ..self }
    }

    /// Opens the route to members: its use case shows them only what is in
    /// their audience.
    const fn for_members(self) -> Route {
        Route {
            members: true,
            ..self
        }
    }

    /// Marks the route deprecated since `since`, to be removed in
    /// `removed_in`, at least two minor versions later.
    #[allow(dead_code)] // Nothing of the contract is deprecated yet.
    const fn deprecated(self, since: &'static str, removed_in: &'static str) -> Route {
        Route {
            deprecated: Some(Deprecation { since, removed_in }),
            ..self
        }
    }
}

/// A part of the contract that will be removed: since which version it is
/// deprecated, and the first version without it (ADR 21).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Deprecation {
    /// The version that deprecated it, such as `0.11.0`.
    pub since: &'static str,
    /// The first version without it, such as `0.13.0`.
    pub removed_in: &'static str,
}

impl Deprecation {
    /// Whether removal comes at least two minor versions after the
    /// deprecation (or in a later major version), as the contract asks.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_web::routes::Deprecation;
    ///
    /// assert!(Deprecation { since: "0.11.0", removed_in: "0.13.0" }.is_long_enough());
    /// assert!(!Deprecation { since: "0.11.0", removed_in: "0.12.0" }.is_long_enough());
    /// assert!(Deprecation { since: "1.9.0", removed_in: "2.0.0" }.is_long_enough());
    /// ```
    #[must_use]
    pub fn is_long_enough(&self) -> bool {
        use paapeos_core::apps::Version;
        match (
            self.since.parse::<Version>(),
            self.removed_in.parse::<Version>(),
        ) {
            (Ok(since), Ok(removed)) => {
                removed.major > since.major
                    || (removed.major == since.major && removed.minor >= since.minor + 2)
            }
            _ => false,
        }
    }

    /// The headers a deprecated route answers with: `Deprecation`,
    /// `Paapeos-Deprecated-Since`, `Paapeos-Removed-In` and a `Link` to the
    /// compatibility reference.
    #[must_use]
    pub fn headers(&self) -> [(&'static str, String); 4] {
        [
            ("deprecation", "true".to_string()),
            ("paapeos-deprecated-since", self.since.to_string()),
            ("paapeos-removed-in", self.removed_in.to_string()),
            (
                "link",
                "</api/v1/docs/compatibility>; rel=\"deprecation\"".to_string(),
            ),
        ]
    }
}

/// A route; system routes are public, the others need read access.
const fn route(
    method: &'static str,
    path: &'static str,
    kind: Kind,
    summary: &'static str,
    handler: fn() -> MethodRouter<Shared>,
) -> Route {
    let access = match kind {
        Kind::System => Access::Public,
        _ => Access::Read,
    };
    Route {
        method,
        path,
        kind,
        access,
        summary,
        members: false,
        deprecated: None,
        handler,
    }
}

/// The address of a module's page. Routes are a concern of this crate, not of
/// the kernel, which only knows modules by their slug.
pub fn page_path(module: Module) -> &'static str {
    match module {
        Module::Overview => "/overview",
        Module::Apps => "/apps",
        Module::Media => "/media",
        Module::Code => "/code",
        Module::Agents => "/agents",
        Module::Network => "/network",
        Module::Networking => "/networking",
        Module::Security => "/security",
        Module::Infra => "/infra",
        Module::Storage => "/storage",
        Module::Monitoring => "/monitoring",
        Module::Ml => "/ml",
        Module::Vault => "/vault",
        Module::Services => "/services",
        Module::Pool => "/pool",
    }
}

/// The address of a tab of the network (ADR 92): that of the screen it shows,
/// so that an address kept from before leads to its tab. `None` for a tab this
/// build does not know.
#[must_use]
pub fn network_path(tab: NetworkTab) -> Option<&'static str> {
    match (tab, tab.module()) {
        (NetworkTab::Map, _) => Some("/infra/topology"),
        (_, module) => module.map(page_path),
    }
}

/// The address of a tab of the code: the projects at `/code`, the
/// repositories at `/code/repositories`.
#[must_use]
pub fn code_path(tab: CodeTab) -> Option<&'static str> {
    match tab {
        CodeTab::Projects => Some("/code"),
        CodeTab::Repositories => Some("/code/repositories"),
        CodeTab::Unknown => None,
    }
}

/// The address of a place inside paapeOS that a screen leads to; `None`
/// for a place this build does not know, which is drawn as plain text.
///
/// # Examples
///
/// ```
/// use paapeos_core::pool::TaskId;
/// use paapeos_core::presentation::ui::Target;
/// use paapeos_web::routes::target_path;
///
/// assert_eq!(target_path(&Target::Task { task: TaskId(7) }).as_deref(), Some("/pool/tasks/7"));
/// assert_eq!(target_path(&Target::Unknown), None);
/// ```
#[must_use]
pub fn target_path(target: &Target) -> Option<String> {
    match target {
        Target::Module { module } => Some(page_path(*module).to_string()),
        Target::Task { task } => Some(format!("/pool/tasks/{task}")),
        Target::TaskForm => Some("/pool/tasks/new".to_string()),
        Target::EnrolmentForm => Some("/pool/enrol".to_string()),
        Target::Studio { part } if paapeos_core::studio::StudioPart::ALL.contains(part) => {
            Some(format!("/studio/{}", part.slug()))
        }
        // A service id is lowercase letters, digits and hyphens; anything
        // else is no place of this server.
        Target::NetworkFilter { source } => {
            service_id(source).then(|| format!("/network/filters/{source}"))
        }
        Target::NetworkAccess { source } => {
            service_id(source).then(|| format!("/network/access/{source}"))
        }
        Target::NetworkFirewall { source } => {
            service_id(source).then(|| format!("/network/firewalls/{source}"))
        }
        Target::UpdatesItem { item } => item
            .parse::<paapeos_core::updates::ItemRef>()
            .ok()
            .map(|item| format!("/updates/items/{item}")),
        Target::SecurityService { service } => {
            service_id(service).then(|| format!("/security/services/{service}"))
        }
        Target::Updates => Some("/updates".to_string()),
        Target::Trust => Some("/trust".to_string()),
        Target::Programs => Some("/get".to_string()),
        Target::Topology => Some("/infra/topology".to_string()),
        Target::Network { tab } => network_path(*tab).map(str::to_string),
        Target::Checks { group } => {
            let asked: Vec<String> = group
                .iter()
                .filter(|group| !group.is_empty())
                .map(|group| format!("group={}", query_value(group)))
                .collect();
            Some(with_query("/monitoring/checks", &asked))
        }
        Target::Code { tab, q } => {
            let path = code_path(*tab)?;
            let pairs = q
                .as_deref()
                .filter(|q| !q.is_empty())
                .map(|q| format!("q={}", query_value(q)));
            Some(match pairs {
                Some(pair) => format!("{path}?{pair}"),
                None => path.to_string(),
            })
        }
        Target::Machine { machine, measure } => (!machine.is_empty()).then(|| {
            let path = format!("/infra/machines/{}", query_value(machine));
            let asked = measure
                .iter()
                .map(|measure| format!("measure={}", query_value(measure)))
                .collect::<Vec<_>>();
            with_query(&path, &asked)
        }),
        Target::Workload {
            source,
            scope,
            name,
            logs,
        } => {
            let workload =
                paapeos_core::model::WorkloadRef::new(source.clone(), scope.clone(), name.clone());
            workload.is_valid().then(|| {
                let path = workload.page_path();
                let asked = logs
                    .filter(|logs| *logs > 0)
                    .map(|logs| format!("logs={logs}"))
                    .into_iter()
                    .collect::<Vec<_>>();
                with_query(&path, &asked)
            })
        }
        Target::Project { project } => project
            .parse::<paapeos_core::projects::ProjectRef>()
            .ok()
            .map(|project| format!("/projects/{project}")),
        Target::Packages {
            repository: None, ..
        } => Some("/packages".to_string()),
        Target::Packages {
            repository: Some(repository),
            package,
        } => service_id(repository)
            .then(|| with_query(&format!("/packages/{repository}"), &named(package))),
        Target::PackageWays {
            repository,
            package,
        } => service_id(repository)
            .then(|| with_query(&format!("/packages/{repository}/use"), &named(package))),
        Target::MediaHome => Some("/media/titles".to_string()),
        Target::MediaLibrary {
            source,
            library,
            offset,
        } => (service_id(source) && valid_id(library)).then(|| {
            let page = offset
                .filter(|offset| *offset > 0)
                .map_or_else(String::new, |offset| format!("?offset={offset}"));
            format!("/media/titles/{source}/{library}{page}")
        }),
        Target::MediaTitle { source, item } => {
            (service_id(source) && valid_id(item)).then(|| format!("/media/title/{source}/{item}"))
        }
        Target::MediaRequests => Some("/media/requests".to_string()),
        Target::MediaAsk { q } => {
            let pairs: Vec<String> = q
                .iter()
                .filter(|q| !q.is_empty())
                .map(|q| format!("q={}", query_value(q)))
                .collect();
            Some(with_query("/media/ask", &pairs))
        }
        Target::MediaWanted { source, item } => (service_id(source)
            && item.parse::<paapeos_core::media_requests::Wanted>().is_ok())
        .then(|| format!("/media/ask/{source}/{item}")),
        Target::Conversation {
            inbox,
            conversation,
        } => service_id(inbox).then(|| {
            format!(
                "/messages/{inbox}/thread?conversation={}",
                query_value(conversation)
            )
        }),
        Target::Folder {
            source,
            path,
            offset,
        } => service_id(source).then(|| {
            let mut url = format!("/files/{source}?path={}", query_value(path.as_str()));
            if let Some(offset) = offset.filter(|offset| *offset > 0) {
                url.push_str(&format!("&offset={offset}"));
            }
            url
        }),
        Target::File { source, path } => service_id(source)
            .then(|| format!("/files/{source}?path={}", query_value(path.as_str()))),
        Target::GameLibrary {
            search,
            platform,
            favourites,
            playable,
            offset,
        } => {
            let mut pairs = Vec::new();
            if let Some(search) = search {
                pairs.push(format!("search={}", query_value(search)));
            }
            if let Some(platform) = platform {
                pairs.push(format!("platform={}", query_value(platform)));
            }
            if *favourites {
                pairs.push("favourites=true".to_string());
            }
            if *playable {
                pairs.push("playable=true".to_string());
            }
            if let Some(offset) = offset.filter(|offset| *offset > 0) {
                pairs.push(format!("offset={offset}"));
            }
            Some(with_query("/games/library", &pairs))
        }
        Target::AppScreen { app, screen, item } => {
            let app = paapeos_core::apps::AppId::new(app).ok()?;
            let screen = paapeos_core::apps::LocalId::new(screen).ok()?;
            let item = item.as_deref().and_then(paapeos_core::apps::item);
            let pairs: Vec<String> = item
                .map(|item| format!("item={item}"))
                .into_iter()
                .collect();
            Some(with_query(&format!("/apps/{app}/screens/{screen}"), &pairs))
        }
        Target::Converter { converter } => {
            service_id(converter).then(|| format!("/games/converters/{converter}"))
        }
        Target::GameSend { source, game, app } => service_id(source).then(|| {
            let mut pairs = vec![format!("source={source}")];
            pairs.extend(game.map(|game| format!("game={game}")));
            pairs.extend(app.map(|app| format!("app={app}")));
            with_query("/games/send", &pairs)
        }),
        Target::GamePlay { game, computer } => {
            let mut pairs = vec![format!("game={}", query_value(game))];
            if let Some(computer) = computer {
                pairs.push(format!("computer={}", query_value(computer)));
            }
            Some(with_query("/games/play", &pairs))
        }
        Target::FileSearch { q, source } => {
            let mut pairs = Vec::new();
            if !q.is_empty() {
                pairs.push(format!("q={}", query_value(q)));
            }
            if let Some(source) = source {
                pairs.push(format!("source={}", query_value(source)));
            }
            Some(with_query("/files/search", &pairs))
        }
        Target::StudyDeck { deck } => Some(format!("/study/decks/{deck}")),
        Target::StudyDeckManage { deck } => Some(format!("/study/decks/{deck}/manage")),
        Target::StudyCard { deck, card } => Some(format!("/study/decks/{deck}/cards/{card}")),
        Target::StudyReview { deck, card: None } => Some(format!("/study/decks/{deck}/review")),
        Target::StudyReview {
            deck,
            card: Some(card),
        } => Some(format!("/study/decks/{deck}/review?card={card}")),
        Target::Notifications => Some("/notifications".to_string()),
        Target::Devices => Some("/sessions".to_string()),
        Target::Outbox { state: None } => Some("/outbox".to_string()),
        Target::Outbox { state: Some(state) } => {
            Some(format!("/outbox?state={}", query_value(state)))
        }
        Target::Settings { part, item } => {
            let slug = paapeos_core::settings::SettingsPart::ALL
                .contains(part)
                .then(|| part.slug())?;
            match item {
                None => Some(format!("/settings/{slug}")),
                Some(item) => {
                    let valid = if *part == paapeos_core::settings::SettingsPart::People {
                        paapeos_core::credentials::valid_name(item)
                    } else {
                        settings_item(item)
                    };
                    valid.then(|| format!("/settings/{slug}/{item}"))
                }
            }
        }
        _ => None,
    }
}

/// The thing of a repository a place is of, as a query.
fn named(package: &Option<String>) -> Vec<String> {
    let package = package.iter();
    package
        .map(|package| format!("package={}", query_value(package)))
        .collect()
}

/// `path`, with the pairs of a query when there are any.
fn with_query(path: &str, pairs: &[String]) -> String {
    if pairs.is_empty() {
        path.to_string()
    } else {
        format!("{path}?{}", pairs.join("&"))
    }
}

/// `text` as a value of a query string: every byte but the unreserved
/// ones of RFC 3986 percent-encoded.
///
/// ```
/// use paapeos_web::routes::query_value;
///
/// assert_eq!(query_value("!family:example.org"), "%21family%3Aexample.org");
/// ```
#[must_use]
pub fn query_value(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Whether `item` can be an item of the settings: a service's id, or
/// `new:` and an adapter's name.
fn settings_item(item: &str) -> bool {
    let id = item.strip_prefix("new:").unwrap_or(item);
    service_id(id)
}

/// Whether `id` can be a service's id: lowercase letters, digits and
/// hyphens. Anything else is no place of this server.
fn service_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Every route the server answers, in the order they are listed.
///
/// # Examples
///
/// ```
/// use paapeos_web::routes::{catalog, Access};
///
/// let routes = catalog();
/// let health = routes.iter().find(|route| route.path == "/healthz").unwrap();
/// assert_eq!(health.access, Access::Public);
/// ```
pub fn catalog() -> Vec<Route> {
    let mut catalog = core_catalog();
    catalog.extend(studio_catalog());
    catalog
}

/// The Studio's routes (ADR 29).
fn studio_catalog() -> Vec<Route> {
    use crate::controllers::studio;
    use Kind::Api;
    vec![
        route(
            "GET",
            "/api/v1/studio/ui",
            Api,
            "The Studio as a screen of generic blocks: what each part holds, then the parts",
            || get(studio::studio_ui),
        ),
        route(
            "GET",
            "/api/v1/studio/photos",
            Api,
            "The caller's own photo libraries: counts, the newest items, albums (never another person's)",
            || get(studio::photos),
        )
        .for_members(),
        route(
            "GET",
            "/api/v1/studio/photos/ui",
            Api,
            "The caller's own photos as a screen of generic blocks, translated",
            || get(studio::photos_ui),
        )
        .for_members(),
        route(
            "GET",
            "/api/v1/studio/photos/search",
            Api,
            "Search the caller's own photos (q=...; view=ui for a screen)",
            || get(studio::photo_search),
        )
        .for_members(),
        route(
            "GET",
            "/api/v1/studio/photos/{service}/{id}/thumbnail",
            Api,
            "A small image of one of the caller's own photos, through the server",
            || get(studio::photo_thumbnail),
        )
        .for_members(),
        route(
            "GET",
            "/api/v1/studio/images",
            Api,
            "The image generators: their workflows, models and jobs",
            || get(studio::images),
        ),
        route(
            "GET",
            "/api/v1/studio/images/ui",
            Api,
            "The image generators as a screen of generic blocks, translated",
            || get(studio::images_ui),
        ),
        route(
            "POST",
            "/api/v1/studio/images",
            Api,
            "Run a workflow ({workflow, prompt, negative?, seed?, width?, height?, steps?, model?}); an operator, or whom a rule lets operate the generator; audited",
            || post(studio::generate),
        )
        .with(Access::Act),
        route(
            "GET",
            "/api/v1/studio/images/{service}/{job}",
            Api,
            "One image job: where it stands, who asked, how many images it made",
            || get(studio::image_job),
        ),
        route(
            "GET",
            "/api/v1/studio/images/{service}/{job}/{index}",
            Api,
            "One image a job made, through the server, as the job's result names it",
            || get(studio::image_result),
        ),
        route(
            "GET",
            "/api/v1/studio/videos",
            Api,
            "Video jobs: the presets, and the newest jobs with their progress and results",
            || get(studio::videos),
        ),
        route(
            "GET",
            "/api/v1/studio/videos/ui",
            Api,
            "Video jobs as a screen of generic blocks, translated",
            || get(studio::videos_ui),
        ),
        route(
            "POST",
            "/api/v1/studio/videos",
            Api,
            "Apply a preset to a source ({preset, source: {bundle, file}, start_ms?, end_ms?, at_ms?}): a task of the pool; operator only, audited",
            || post(studio::submit_video),
        )
        .with(Access::Act),
        route(
            "GET",
            "/api/v1/studio/games",
            Api,
            "Game projects, each with its exports and its newest builds: state, who started it, what it left",
            || get(studio::games),
        ),
        route(
            "GET",
            "/api/v1/studio/games/ui",
            Api,
            "Game projects as a screen of generic blocks, translated",
            || get(studio::games_ui),
        ),
        route(
            "POST",
            "/api/v1/studio/games/{project}/builds",
            Api,
            "Build a project at a commit ({export, commit}): a task of the pool; operator only, audited",
            || post(studio::build_game),
        )
        .with(Access::Act),
    ]
}

/// Every route but the Studio's.
fn core_catalog() -> Vec<Route> {
    use Kind::{Api, Mcp, Page, System};
    vec![
        route(
            "GET",
            "/",
            Page,
            "The home of whoever is signed in: the visual shell where it is on, else the overview",
            || get(pages::front),
        ),
        route(
            "GET",
            "/overview",
            Page,
            "Overview: overall health and what needs attention",
            || get(pages::overview),
        ),
        route(
            "GET",
            "/apps",
            Page,
            "Every web app, with whether it answers",
            || get(pages::apps),
        ),
        route(
            "GET",
            "/media",
            Page,
            "Media libraries and what is playing",
            || get(pages::media),
        ),
        route(
            "GET",
            "/code",
            Page,
            "Code: the owner's active projects, and the repositories in a tab of their own",
            || get(pages::code),
        ),
        route(
            "GET",
            "/code/repositories",
            Page,
            "Every repository of every code host, with a filter (?q=)",
            || get(pages::code_repositories),
        ),
        route(
            "GET",
            "/agents",
            Page,
            "AI agents and the workloads that run them",
            || get(pages::agents),
        ),
        route(
            "GET",
            "/infra",
            Page,
            "Machines, cluster nodes and workloads",
            || get(pages::infra),
        ),
        route(
            "GET",
            "/infra/machines/{name}",
            Page,
            "One machine against its limits, and what fills its memory (?measure=processor, memory or disk)",
            || get(pages::machine),
        ),
        route(
            "GET",
            "/infra/topology",
            Page,
            "Lab topology, direct neighbours and SVG download",
            || get(topology::show),
        ),
        route(
            "GET",
            "/workloads/{source}/{scope}/{name}",
            Page,
            "One workload: why it is or is not running, what to do first; its logs for an operator who asks (?logs=)",
            || get(workloads::screen_page),
        ),
        route(
            "GET",
            "/storage",
            Page,
            "Filesystems and replicated volumes",
            || get(pages::storage),
        ),
        route(
            "GET",
            "/network",
            Page,
            "Every name, as each DNS server resolves it",
            || get(pages::network),
        ),
        route(
            "GET",
            "/network/filters/{id}",
            Page,
            "One DNS filter: what it blocks most, its local records, its lists and its leases; forms for operators",
            || get(pages::network_filter),
        ),
        route(
            "GET",
            "/network/firewalls/{id}",
            Page,
            "One firewall, read only: what is open to the outside in plain words, its certificates, zones, rules, forwards and leases",
            || get(pages::network_firewall),
        ),
        route(
            "GET",
            "/network/access/{id}",
            Page,
            "One way into the lab from outside: whether it can work, its devices, and letting one in (operators)",
            || get(pages::network_access),
        ),
        route(
            "GET",
            "/networking",
            Page,
            "Ports, bandwidth, speed tests and network health checks",
            || get(pages::networking),
        ),
        route(
            "GET",
            "/updates",
            Page,
            "Updates: one sentence, what is available, everything installed and whether it was checked",
            || get(pages::updates),
        ),
        route(
            "GET",
            "/updates/items/{*item}",
            Page,
            "One item of updates: what changes, the vulnerabilities it fixes, its history and the actions",
            || get(pages::updates_item),
        ),
        route(
            "GET",
            "/packages",
            Page,
            "Packages and images: how much room they take, what takes it, and each repository (ADR 91)",
            || get(pages::packages),
        ),
        route(
            "GET",
            "/packages/{repository}",
            Page,
            "One repository of packages, and with `package` one thing of it with its versions",
            || get(pages::package_repository),
        ),
        route(
            "GET",
            "/packages/{repository}/use",
            Page,
            "The exact lines a device uses a repository of packages with, for each system",
            || get(pages::package_ways),
        ),
        route(
            "GET",
            "/projects",
            Page,
            "Projects: one sentence, what waits for the owner, one line per project (ADR 37)",
            || get(pages::projects),
        )
        .for_members(),
        route(
            "GET",
            "/projects/{service}/{owner}/{name}",
            Page,
            "One project: what waits, its roadmap, what is in progress and to do, pull requests with their checks, releases",
            || get(pages::project),
        )
        .for_members(),
        route(
            "GET",
            "/media/titles",
            Page,
            "Films and series: what the caller was watching, then a row for each library (ADR 64)",
            || get(pages::media_titles),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/media/titles/{source}/{library}",
            Page,
            "The films or series of one library, a page at a time (offset=)",
            || get(pages::media_library),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/media/title/{source}/{item}",
            Page,
            "One film, series, season or episode",
            || get(pages::media_title),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/media/requests",
            Page,
            "What was asked of the request managers, each followed to where it is now, under the search (ADR 64)",
            || get(pages::media_requests),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/media/ask",
            Page,
            "One search over what the library has and what can be asked for, with the button that asks (q=)",
            || get(pages::media_ask),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/media/ask/{source}/{item}",
            Page,
            "One title that may be asked for: its seasons and the language of a subtitle to choose, and the button that asks",
            || get(pages::media_wanted),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/security",
            Page,
            "Who may reach each service, what publishes it, and the server's certificates: one sentence, then what to look at (ADR 33)",
            || get(pages::security),
        ),
        route(
            "GET",
            "/security/services/{id}",
            Page,
            "One service's reach: declared, seen, each finding with its correction; forms for operators",
            || get(pages::security_service),
        ),
        route(
            "GET",
            "/trust",
            Page,
            "Trust this server: its authority, its fingerprint, and the one right step for the reader's system",
            || get(security::trust_page),
        )
        .with(Access::Public),
        route(
            "GET",
            "/trust/house.crt",
            Page,
            "The server's authority certificate (PEM), public data only",
            || get(security::certificate),
        )
        .with(Access::Public),
        route(
            "GET",
            "/trust/house.mobileconfig",
            Page,
            "A configuration profile with the server's authority, for iPhone, iPad and Mac",
            || get(security::profile),
        )
        .with(Access::Public),
        route(
            "GET",
            "/monitoring",
            Page,
            "Firing alerts and health checks",
            || get(pages::monitoring),
        ),
        route(
            "GET",
            "/monitoring/checks",
            Page,
            "The health checks of one group",
            || get(pages::monitoring_checks),
        ),
        route("GET", "/ml", Page, "Models served and published", || {
            get(pages::machine_learning)
        }),
        route(
            "GET",
            "/vault",
            Page,
            "Whether the password vault answers",
            || get(pages::vault),
        ),
        route(
            "GET",
            "/services",
            Page,
            "The service map: every registered service, what it feeds and whether it answers",
            || get(pages::services),
        ),
        route(
            "GET",
            "/pool",
            Page,
            "The machine pool: its machines, the capacity they offer now and the newest tasks",
            || get(pages::pool),
        ),
        route(
            "GET",
            "/pool/enrol",
            Page,
            "Form that creates a single-use enrolment token for a machine (operators)",
            || get(pages::pool_enrol),
        ),
        route(
            "GET",
            "/pool/phone",
            Page,
            "The page a phone's enrolment code opens (its token in the fragment): the same for everyone, with the line for the terminal app; spends and reveals nothing",
            || get(pages::pool_phone),
        )
        .with(Access::Public),
        route(
            "GET",
            "/pool/tasks/new",
            Page,
            "Form that submits a task to the pool (operators)",
            || get(pages::pool_task_form),
        ),
        route(
            "GET",
            "/settings",
            Page,
            "Settings: services, network, certificates, people, communications, interface and history, changed here over the configuration file (ADR 30), and the failures reported (ADR 60)",
            || get(settings_pages::settings_index),
        )
        .with(Access::Act),
        route(
            "GET",
            "/settings/{part}",
            Page,
            "One part of the settings, with where each value comes from and, for operators, its forms",
            || get(settings_pages::settings_part),
        )
        .with(Access::Act),
        route(
            "GET",
            "/settings/{part}/{item}",
            Page,
            "One item of the settings: a service, or the form that adds one of an adapter",
            || get(settings_pages::settings_item),
        )
        .with(Access::Act),
        route(
            "GET",
            "/studio/{part}",
            Page,
            "One part of the Studio (photos, images, videos, games), with its details (ADR 29)",
            || get(pages::studio_part),
        ),
        route(
            "GET",
            "/pool/tasks/{id}",
            Page,
            "One task of the pool: its attempts, how the scheduler saw each machine, its output",
            || get(pages::pool_task),
        ),
        route(
            "GET",
            "/files/search",
            Page,
            "What a search of the caller's folders by name found (?q=, &source= for one of them) (ADR 36)",
            || get(pages::files_search),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/files/{source}",
            Page,
            "A folder or a file of the caller's source (?path=, &offset=): its entries, or opening and downloading it (ADR 36)",
            || get(pages::files_place),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/messages/{inbox}/thread",
            Page,
            "One conversation of the caller's own inbox (?conversation=): its messages, mark read, reply (ADR 32)",
            || get(pages::conversation),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/study/decks/{deck}",
            Page,
            "One of the caller's study decks: what is due, add a card, its cards and the way to its menu (ADR 32)",
            || get(pages::study_deck),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/study/decks/{deck}/manage",
            Page,
            "One of the caller's study decks in its own menu: remove it, asked first (ADR 32)",
            || get(pages::study_deck_manage),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/study/decks/{deck}/cards/{card}",
            Page,
            "One card of the caller's deck: its front and back, change it or remove it (ADR 32)",
            || get(pages::study_card),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/study/decks/{deck}/review",
            Page,
            "Review a deck one card at a time (?card= shows its answer and the grades)",
            || get(pages::study_review),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/notifications",
            Page,
            "The caller's own notifications, and the form that chooses what they are told of (ADR 63)",
            || get(pages::notifications),
        )
        .with(Access::Act)
        // Each person reads and chooses only their own.
        .for_members(),
        route(
            "GET",
            "/outbox",
            Page,
            "The outbox of communications (?state=): each delivery's state and why it failed; subjects and sending again for operators (ADR 32)",
            || get(pages::outbox),
        ),
        route(
            "GET",
            "/sections/{id}",
            Page,
            "A section: the apps installed in it and the widgets they place there",
            || get(apps::section_page),
        )
        .for_members(),
        route(
            "GET",
            "/apps/{id}/screens/{widget}",
            Page,
            "A screen of an app's own (?item= names one thing of a list); 404 for an app the caller does not see (ADR 87)",
            || get(pages::app_screen),
        )
        .for_members(),
        route(
            "GET",
            "/lang/{code}",
            Page,
            "Choose the interface language (en, es, pt) and go back",
            || get(pages::set_lang),
        )
        .with(Access::Public),
        route(
            "GET",
            "/theme/{mode}",
            Page,
            "Choose the theme (auto, light, dark) and go back",
            || get(pages::set_theme),
        )
        .with(Access::Public),
        route(
            "GET",
            "/refresh/{state}",
            Page,
            "Turn the automatic refresh of pages on or off for this browser, and go back",
            || get(pages::set_refresh),
        )
        .with(Access::Public),
        route(
            "GET",
            "/login",
            Page,
            "Sign in: exchange an API token for a browser session",
            || get(session::login_page),
        )
        .with(Access::Public),
        route(
            "POST",
            "/login",
            Page,
            "Sign in form (name and password, or token; next, remember): sets an HttpOnly session cookie",
            || post(session::login),
        )
        .with(Access::Public),
        route(
            "GET",
            "/password",
            Page,
            "Where a signed-in user chooses their password (ADR 89)",
            || get(password::password_page),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "POST",
            "/password",
            Page,
            "Keeps the new password of the signed-in user (form: csrf, current, password, next); same site only",
            || post(password::choose_password),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/login/code",
            Page,
            "Asks for the code of the authenticator app after the right password, or for a recovery code (?with=recovery) (ADR 90)",
            || get(second_factor::code_page),
        )
        .with(Access::Public),
        route(
            "POST",
            "/login/code",
            Page,
            "The code of a sign-in whose password was right (form: code, with): sets the session cookie; same site only",
            || post(second_factor::code_typed),
        )
        .with(Access::Public),
        route(
            "GET",
            "/second-factor",
            Page,
            "Where a signed-in user turns their second factor on and off (ADR 90)",
            || get(second_factor::second_factor_page),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "POST",
            "/second-factor",
            Page,
            "A step of turning the second factor of the signed-in user on or off (form: csrf, step = begin, later, password, create, prove, on or off, next, username, password, code); same site only",
            || post(second_factor::turn),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "POST",
            "/login/known",
            Page,
            "The browser of a signed-out, remembered session opens it again or forgets it (form: csrf, next, forget); same site only",
            || post(session::come_back),
        )
        .with(Access::Public),
        route(
            "POST",
            "/logout",
            Page,
            "Sign out form (csrf, forget): a remembered browser is signed out and kept, to come back with one button; `forget`, or any other session, ends it",
            || post(session::logout),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/sessions",
            Page,
            "Devices: the signed-in sessions the caller may see, to sign out or revoke",
            || get(session::sessions_page),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/get",
            Page,
            "Applications: the project's own for the reader's device first, then the others (ADR 59, ADR 86); signed in, what else this server keeps",
            || get(applications::applications),
        )
        .with(Access::Public),
        route(
            "GET",
            "/get/{device}",
            Page,
            "The steps that install the application on one kind of device: android, iphone, tv or computer; `start=1` starts the download",
            || get(applications::device),
        )
        .with(Access::Public),
        route(
            "GET",
            "/get/{key}/{platform}",
            Page,
            "The kept file of one of the project's own clients, over https; 6 a minute and 30 an hour from one address, then 429",
            || get(applications::file),
        )
        .with(Access::Public),
        route(
            "POST",
            "/sessions/approves",
            Page,
            "Whether this device answers the requests of others (csrf, never): for the browser that asks, alone",
            || post(session::form_approves),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "POST",
            "/sessions/revoke",
            Page,
            "Revoke button of the Devices page (id, csrf); audited",
            || post(session::form_revoke),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/credentials",
            Page,
            "Programs: the credentials of agents, clients and other programs, to issue and revoke (operators every one, anyone else in person their own)",
            || get(credentials::page_list),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "POST",
            "/credentials",
            Page,
            "Issue form of the Programs page (name, kind, role, expires_in_days, reads_messages, reads_photos, reads_study, reads_files, reads_apps, csrf): shows the token once; audited",
            || post(credentials::page_issue),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "POST",
            "/credentials/revoke",
            Page,
            "Revoke button of the Programs page (id, csrf); audited",
            || post(credentials::page_revoke),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "POST",
            "/login/sso",
            Page,
            "Sign in with the identity provider (next, remember, fresh: prove it there again, choose: another account): a page that moves on there with PKCE, state and nonce; same site only",
            || post(sso::start),
        )
        .with(Access::Public),
        route(
            "GET",
            "/login/provider/{file}",
            System,
            "What a page of signing in draws the provider's own button with, when it prescribes one: button.css, mark.png, font.woff2 and its licence, font-OFL.txt",
            || get(sso::button_file),
        )
        .with(Access::Public),
        route(
            "GET",
            "/login/sso/callback",
            Page,
            "Where the identity provider sends the browser back (state, code, iss, error): checks the ID token and opens a session",
            || get(sso::callback),
        )
        .with(Access::Public),
        route(
            "POST",
            "/login/sso/logout",
            Api,
            "Back-channel logout from the identity provider (form: logout_token): ends the sessions it names",
            || post(sso::backchannel),
        )
        .with(Access::Public),
        route(
            "GET",
            "/login/continue",
            Page,
            "Go on to an application behind the reverse proxy (to, try): a page that moves on there with a ticket for whoever is signed in and granted it, else to sign in first",
            || get(forward_auth::go_on),
        )
        .with(Access::Public),
        route(
            "GET",
            paths::AUTHORIZE,
            Page,
            "Sign in to an application of `[openid_provider]` (OpenID Connect, code with PKCE): a page that moves on there with a code, else to sign in or type a code first",
            || get(openid::authorize),
        )
        .with(Access::Public),
        route(
            "POST",
            paths::AUTHORIZE,
            Page,
            "The same, asked with a form of the application's page",
            || post(openid::authorize_form),
        )
        .with(Access::Public),
        route(
            "GET",
            paths::CONFIRM,
            Page,
            "The code of an authenticator app that an application asks for",
            || get(openid::confirm_page),
        )
        .with(Access::Public),
        route(
            "POST",
            paths::CONFIRM,
            Page,
            "That code (csrf, code, with=recovery): on to the application, or another one; same site only",
            || post(openid::confirmed),
        )
        .with(Access::Public),
        route(
            "GET",
            paths::SIGN_OUT,
            Page,
            "An application sends its person here to sign out (post_logout_redirect_uri, client_id, state): asks them",
            || get(openid::sign_out_page),
        )
        .with(Access::Public),
        route(
            "POST",
            paths::SIGN_OUT,
            Page,
            "Sign out (csrf) and go on to where the application said, when it is declared; same site only",
            || post(openid::sign_out),
        )
        .with(Access::Public),
        route(
            "GET",
            "/login/device",
            Page,
            "Sign in from another device: the code and QR code to approve, looked at again until approved",
            || get(device::waiting_page),
        )
        .with(Access::Public),
        route(
            "POST",
            "/login/device",
            Page,
            "Ask to be let in (name or add, next; server, again or cancel): shows a verification code; same site only",
            || post(device::start),
        )
        .with(Access::Public),
        route(
            "GET",
            "/login/device/state",
            Page,
            "How the request of this browser stands, for the waiting page's script: waiting, quiet, answered, none, or removed when its approval was undone",
            || get(device::waiting_state),
        )
        .with(Access::Public),
        route(
            "POST",
            "/login/administrator",
            Page,
            "Create the first administrator (name), for the browser that paaped approve let in; same site only, audited",
            || post(device::administrator),
        )
        .with(Access::Public),
        route(
            "GET",
            "/device/enrol",
            Page,
            "The page an invitation's link opens (its ticket in the fragment): the same for every invitation, with a button; spends and reveals nothing",
            || get(device::enrol),
        )
        .with(Access::Public),
        route(
            "POST",
            "/device/enrol",
            Page,
            "Redeem a single-use invitation (form: ticket) for a remembered browser session; same site only, the same answer for an unknown, spent or expired ticket",
            || post(device::enrol_redeem),
        )
        .with(Access::Public),
        route(
            "POST",
            "/device/enrol/name",
            Page,
            "The display name of whom a live invitation is for (form: ticket), and nothing else; same site only, the same answer for an unknown, spent or expired ticket",
            || post(device::home::invited_name),
        )
        .with(Access::Public),
        route(
            "POST",
            "/device/enrol/app",
            Page,
            "Download the kept Android application with a live invitation (form: ticket, platform), which stays good; same site only, one same page for any other ticket or when nothing is kept",
            || post(device::enrol_app),
        )
        .with(Access::Public),
        route(
            "GET",
            "/device/invite",
            Page,
            "Invite a person's device by QR code (`for`, operators): what it does and its button; makes nothing",
            || get(device::invite_page),
        )
        .with(Access::Act),
        route(
            "POST",
            "/device/invite",
            Page,
            "Make a single-use invitation for a person of the roster (person, csrf) and show its QR code once, with its link for a member; audited",
            || post(device::invite_make),
        )
        .with(Access::Act),
        route(
            "GET",
            "/device",
            Page,
            "Approve a device: what asks to sign in, the request of code or the newest one; changes nothing",
            || get(device::approve_page),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "POST",
            "/device",
            Page,
            "Answer a request (code, csrf; choice or typed with the verification code, who, role, term; or decision=deny); one answer each, audited",
            || post(device::decide),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "POST",
            "/actions/restart",
            Page,
            "Restart button of the Infra page (source, scope, kind, name, csrf); audited",
            || post(actions::form_restart),
        )
        .with(Access::Act),
        route(
            "POST",
            "/actions/command",
            Page,
            "Any command or form of a screen (csrf, command as JSON, the form's fields; one with a file as multipart/form-data); the use case checks the role and audits",
            || post(actions::form_command),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/api/v1/context",
            Api,
            "Markdown for agents: the owner's rules, then the live state of every module as fenced data; ?detail=full adds the inventory and the routes",
            || get(api::api_context),
        ),
        route(
            "GET",
            "/context.md",
            Api,
            "Same document as /api/v1/context",
            || get(api::api_context),
        ),
        route("GET", "/api/v1/routes", Api, "This catalog", || {
            get(api::api_routes)
        }),
        route(
            "GET",
            "/api/v1/version",
            Api,
            "Server name and version, the contract's major version (api), the oldest client served in full (min_client), the features and the Android client it hands out (android)",
            || get(contract::version),
        )
        .with(Access::Public),
        route(
            "GET",
            "/api/v1/schema",
            Api,
            "JSON Schema (draft 2020-12) of the public JSON types: screens, events, sections, the error envelope",
            || get(contract::schema),
        )
        .with(Access::Public),
        route(
            "GET",
            "/api/v1/docs",
            Api,
            "Every reference page compiled into this server: slug and title",
            || get(contract::docs),
        )
        .with(Access::Public),
        route(
            "GET",
            "/api/v1/docs/{slug}",
            Api,
            "One reference page, as Markdown",
            || get(contract::doc),
        )
        .with(Access::Public),
        route(
            "GET",
            "/api/v1/failures",
            Api,
            "What can go wrong and what to do about it, said in the caller's language",
            || get(contract::failures),
        )
        .with(Access::Public),
        route(
            "POST",
            "/api/v1/reports",
            Api,
            "Send a report of a failure to this server, to be read by its operators; cleaned again here, bounded and throttled",
            || post(reports::report),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/api/v1/reports",
            Api,
            "The failures reported, grouped by code and place, newest first, each with the address of an issue to open; operators",
            || get(reports::reports),
        )
        .with(Access::Act),
        route(
            "POST",
            "/api/v1/reports/{key}/solved",
            Api,
            "Mark the reports of one failure solved; a later report of it opens it again; operators, audited",
            || post(reports::solve),
        )
        .with(Access::Act),
        route(
            "GET",
            "/api/v1/whoami",
            Api,
            "Who the caller is: the access mode, and the caller's name, role and kind",
            || get(api::api_whoami),
        )
        .for_members(),
        route(
            "GET",
            "/api/v1/device/requests",
            Api,
            "What waits for the caller to answer: each request with what asks, from where, for whom and as what, in words, and how it is answered (choose among three codes, or type one); the approvals they may undo, the invitations that wait and the device they are adding. Browser sessions only",
            || get(device::home::requests),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/api/v1/device/requests/{id}",
            Api,
            "One request as it would be approved (?who=, role=, term=), and the users and roles to choose from. Browser sessions only",
            || get(device::home::request),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "POST",
            "/api/v1/device/requests/{id}",
            Api,
            "The one answer to a request ({answer, chosen}, or {refuse: true}; optionally user, role, today): a wrong code ends it. Browser sessions only, with their CSRF token; audited",
            || post(device::home::answer),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "POST",
            "/api/v1/device/approvals/{id}/undo",
            Api,
            "Undo an approval of the last day: its device is out, what it approved in turn, and the user it created when nothing else is theirs. Browser sessions only, with their CSRF token; audited",
            || post(device::home::undo_approval),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "POST",
            "/api/v1/device/offer",
            Api,
            "Show an address for another device of the caller: this server and a marker, no secret. Browser sessions only, with their CSRF token",
            || post(device::home::offer),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "DELETE",
            "/api/v1/device/offer",
            Api,
            "End the address the caller shows for another device. Browser sessions only, with their CSRF token",
            || delete(device::home::end_offer),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "POST",
            "/api/v1/device/invitations",
            Api,
            "Invite a person ({name, role}), created when the name is new: a link good for 24 hours for a member, a QR code good for 10 minutes for anybody else. Operators in a browser session, with their CSRF token; audited",
            || post(device::home::invite),
        )
        .with(Access::Act),
        route(
            "DELETE",
            "/api/v1/device/invitations/{id}",
            Api,
            "Take back an invitation that waits. Operators in a browser session, with their CSRF token; audited",
            || delete(device::home::cancel_invitation),
        )
        .with(Access::Act),
        route(
            "POST",
            "/api/v1/device/invite",
            Api,
            "Create a single-use device invitation with a personal operator token: of one's own ({name, role}), or of a person of the roster ({person}, ADR 44)",
            || post(device::api_invite),
        )
        .with(Access::Act),
        route(
            "POST",
            "/api/v1/device/enrol",
            Api,
            "Redeem a single-use invitation for a native device credential",
            || post(device::api_enrol),
        )
        .with(Access::Public),
        route(
            "POST",
            "/api/v1/device/approve",
            Api,
            "Approve a short code with a personal API token",
            || post(device::api_approve),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "POST",
            "/api/v1/device/lookup",
            Api,
            "What waits with a short code (kind, name, address, when), to see before approving it, with a personal API token ({code})",
            || post(device::api_lookup),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "POST",
            "/api/v1/device/code",
            Api,
            "Ask to sign in from another device (RFC 8628, form: device_name): device code, user code, approval link, QR code",
            || post(device::api_code),
        )
        .with(Access::Public),
        route(
            "POST",
            "/api/v1/device/token",
            Api,
            "Collect an approved device's credential (RFC 8628, form: grant_type, device_code); errors as RFC 6749",
            || post(device::api_token),
        )
        .with(Access::Public),
        route(
            "GET",
            "/api/v1/settings",
            Api,
            "The settings that can be changed here (ADR 30): the version, each key's value now, its origin (default, file, here) and the file's value; viewers and operators",
            || get(settings_pages::api_settings),
        )
        .with(Access::Act),
        route(
            "GET",
            "/api/v1/settings/history",
            Api,
            "The versions of the settings kept, newest first: when, who and which keys",
            || get(settings_pages::api_history),
        )
        .with(Access::Act),
        route(
            "POST",
            "/api/v1/session/password",
            Api,
            "Sign in on a program with a name and a password ({name, password, device}): a credential of its own, as an approved device collects (ADR 89)",
            || post(password::api_sign_in),
        )
        .with(Access::Public),
        route(
            "POST",
            "/api/v1/session/code",
            Api,
            "The second step of that sign-in, for a user with a second factor ({ticket, code}): answers as the first (ADR 90)",
            || post(second_factor::api_code),
        )
        .with(Access::Public),
        route(
            "POST",
            "/api/v1/session/application",
            Api,
            "Go on to an application behind the reverse proxy in a window of paapeOS on a person's own device ({to, try}): its address with a ticket",
            || post(forward_auth::enter_from_a_device),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/api/v1/sessions",
            Api,
            "Signed-in sessions: all for an operator, the caller's token's otherwise; never a secret",
            || get(session::api_sessions),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "DELETE",
            "/api/v1/sessions/{id}",
            Api,
            "Revoke one session the caller may see; audited",
            || delete(session::api_revoke),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/api/v1/audit",
            Api,
            "The audit log, newest first (?limit= at most 1000, ?actor= ?action= ?target= ?since= ?outcome=): who did what, when, through which front end, and how it ended",
            || get(api::api_audit),
        ),
        route(
            "GET",
            "/api/v1/credentials",
            Api,
            "Credentials of programs, newest first: name, kind, role, owner, expiry; never a token (operators every one, anyone else in person their own)",
            || get(credentials::api_list),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "POST",
            "/api/v1/credentials",
            Api,
            "Issue a credential (name, kind, role up to the caller's, expires_in_days): the token is answered once; audited",
            || post(credentials::api_create),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "DELETE",
            "/api/v1/credentials/{id}",
            Api,
            "Revoke a credential: its next request is refused; audited",
            || delete(credentials::api_revoke),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/api/v1/history/{service}",
            Api,
            "One service's health samples, newest first (?limit=, at most 10000)",
            || get(api::api_history),
        ),
        route(
            "POST",
            "/api/v1/actions/restart",
            Api,
            "Rolling restart of a workload ({source, scope, kind, name}; namespace still read for scope); an operator, or whom a rule lets operate the source, in an allowed scope, audited",
            || post(actions::api_restart),
        )
        .with(Access::Act),
        route(
            "GET",
            "/api/v1/actions",
            Api,
            "The action catalog: every action this server offers now (native, and those granted to apps), with its parameters, role, confirmation, whether it is destructive and can be dry run",
            || get(catalog::list),
        ),
        route(
            "POST",
            "/api/v1/actions/{id}",
            Api,
            "Run an action of the catalog ({arguments, dry_run?}; Idempotency-Key runs it once): answers its operation, or what a dry run would do; refusals are the error envelope",
            || post(catalog::call),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/api/v1/operations/{id}",
            Api,
            "Where an operation of the caller stands (requested, running, succeeded, failed, refused, uncertain)",
            || get(catalog::operation),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/api/v1/workloads/{source}/{scope}/{name}",
            Api,
            "Why a workload is or is not running: instances with phase, reason, restarts and last end, and recent events; outside text",
            || get(workloads::api_diagnose),
        ),
        route(
            "GET",
            "/api/v1/workloads/{source}/{scope}/{name}/logs",
            Api,
            "A workload's last lines (?tail=, at most 1000), bounded in bytes and time, secrets redacted; operator only, audited; outside text",
            || get(workloads::api_logs),
        )
        .with(Access::Act),
        route(
            "GET",
            "/api/v1/overview",
            Api,
            "Overall health and the list of what needs attention",
            || get(api::api_overview),
        ),
        route(
            "GET",
            "/api/v1/apps",
            Api,
            "Apps with URL, source and health",
            || get(api::api_apps),
        )
        .for_members(),
        route(
            "GET",
            "/api/v1/media",
            Api,
            "Media servers: libraries and current playback",
            || get(api::api_media),
        ),
        route("GET", "/api/v1/media/requests/search", Api, "Find films and series that may be requested", || get(media_requests::search)).with(Access::Act).for_members(),
        route("GET", "/api/v1/media/requests", Api, "The newest media requests, each followed to where it is now", || get(media_requests::followed)).with(Access::Act).for_members(),
        route("GET", "/api/v1/media/search", Api, "Find films and series in the library's catalogues and among those that may be requested", || get(media_requests::everywhere)).with(Access::Act).for_members(),
        route("POST", "/api/v1/media/requests/{source}", Api, "Submit one confirmed media request", || post(media_requests::submit)).with(Access::Act).for_members(),
        route("GET", "/api/v1/media/requests/{source}/title/{item}", Api, "One title that may be requested, with its seasons and the languages of a subtitle", || get(media_requests::title)).with(Access::Act).for_members(),
        route("DELETE", "/api/v1/media/requests/{source}/{request}", Api, "Take a media request back, before anything of it arrived", || delete(media_requests::cancel)).with(Access::Act).for_members(),
        route("GET", "/api/v1/media/requests/{source}/picture/{item}", Api, "A picture of a title that may be requested or was", || get(media_titles::wanted)).with(Access::Act).for_members(),
        route("GET", "/api/v1/media/catalog", Api, "Libraries available for direct playback", || get(media_catalog::catalog)).with(Access::Act).for_members(),
        route("GET", "/api/v1/media/home", Api, "The home screen of the media sources: continue watching, recently added and a shelf for each library", || get(media_titles::home)).with(Access::Act).for_members(),
        route("GET", "/api/v1/media/catalog/{source}/titles/{library}", Api, "A page of the films or series of a library", || get(media_titles::titles)).with(Access::Act).for_members(),
        route("GET", "/api/v1/media/catalog/{source}/title/{item}", Api, "A title with its seasons or episodes and the next to watch", || get(media_titles::title)).with(Access::Act).for_members(),
        route("GET", "/api/v1/media/catalog/{source}/picture/{item}", Api, "A picture of a title at a given width", || get(media_titles::picture)).with(Access::Act).for_members(),
        route("GET", "/api/v1/media/catalog/{source}/pictures", Api, "Up to 24 pictures of titles in one answer", || get(media_titles::pictures)).with(Access::Act).for_members(),
        route("GET", "/api/v1/media/catalog/{source}/{library}", Api, "A page of playable media", || get(media_catalog::items)).with(Access::Act).for_members(),
        route("POST", "/api/v1/media/catalog/{source}/play", Api, "Open a direct-play stream with a device-scoped authorization", || post(media_catalog::play)).with(Access::Act).for_members(),
        route("GET", "/api/v1/media/players", Api, "The devices that can play for each media source, and its applications", || get(media_watch::players)).with(Access::Act).for_members(),
        route("POST", "/api/v1/media/catalog/{source}/watch", Api, "Play a title in the media server's own application, on this device or another", || post(media_watch::watch)).with(Access::Act).for_members(),
        route("GET", "/api/v1/media/watch/{id}", Api, "Where a title asked for with watch stands, for whoever asked", || get(media_watch::status)).with(Access::Act).for_members(),
        route("GET", "/api/v1/media/stream/{id}", Api, "Media bytes; requires the stream-specific authorization cookie", || get(media_catalog::stream)).with(Access::Public),
        route("GET", "/api/v1/media/subtitles", Api, "The subtitles a film or an episode has, misses and was asked for", || get(media_subtitles::list)).with(Access::Act).for_members(),
        route("POST", "/api/v1/media/subtitles/{source}", Api, "Ask a subtitle manager for one subtitle", || post(media_subtitles::ask)).with(Access::Act).for_members(),
        route(
            "GET",
            "/api/v1/code",
            Api,
            "Code hosts and their repositories",
            || get(api::api_code),
        ),
        route(
            "GET",
            "/api/v1/agents",
            Api,
            "Agents with workload and health",
            || get(api::api_agents),
        ),
        route(
            "GET",
            "/api/v1/infra",
            Api,
            "Machines, cluster nodes, workloads",
            || get(api::api_infra),
        ),
        route(
            "GET",
            "/api/v1/infra/topology",
            Api,
            "Devices, observed health and declared connections",
            || get(api::topology),
        ),
        route(
            "GET",
            "/api/v1/ui/infra/topology",
            Api,
            "Topology as translated tables",
            || get(api::topology_screen),
        ),
        route(
            "GET",
            "/api/v1/storage",
            Api,
            "Filesystems and replicated volumes",
            || get(api::api_storage),
        ),
        route(
            "GET",
            "/api/v1/security",
            Api,
            "Every service's declared and seen reach, the server's certificates, and what to look at (ADR 33)",
            || get(security::api),
        ),
        route(
            "GET",
            "/api/v1/security/services/{id}",
            Api,
            "One service's reach: declared, seen, routes, findings and what is not known",
            || get(security::api_service),
        ),
        route(
            "GET",
            "/api/v1/trust",
            Api,
            "The server's authority, public data only: subject, SHA-256 fingerprint, end, PEM",
            || get(security::api_trust),
        )
        .with(Access::Public),
        route(
            "GET",
            "/api/v1/network",
            Api,
            "DNS servers and how each resolves every name",
            || get(api::api_network),
        ),
        route(
            "GET",
            "/api/v1/networking",
            Api,
            "Probed ports and health checks, interface throughput and speed test results",
            || get(api::api_networking),
        ),
        route(
            "GET",
            "/api/v1/monitoring",
            Api,
            "Firing alerts and health checks",
            || get(api::api_monitoring),
        ),
        route(
            "GET",
            "/api/v1/ml",
            Api,
            "Model sources and their models",
            || get(api::api_machine_learning),
        ),
        route(
            "GET",
            "/api/v1/vault",
            Api,
            "Vault status; never secrets",
            || get(api::api_vault),
        ),
        route(
            "GET",
            "/api/v1/services",
            Api,
            "Registered services: adapter, capabilities, modules fed, where each runs, health",
            || get(api::api_services),
        )
        .for_members(),
        route(
            "GET",
            "/api/v1/inventory",
            Api,
            "Machines and devices as the owner declared them: address, role, hardware, how to reach each",
            || get(api::api_inventory),
        ),
        route(
            "GET",
            "/api/v1/adapters",
            Api,
            "Kinds of service this build can talk to, with the options each accepts",
            || get(api::api_adapters),
        ),
        route(
            "GET",
            "/api/v1/ui/{module}",
            Api,
            "One module's screen as generic blocks, translated (Accept-Language): for any front end",
            || get(api::api_ui),
        )
        .for_members(),
        route(
            "GET",
            "/api/v1/sections",
            Api,
            "Every section of the navigation, built-in and declared, in order",
            || get(apps::sections),
        )
        .for_members(),
        route(
            "GET",
            "/api/v1/sections/{id}/apps",
            Api,
            "The apps of a section and the widgets they place there, as blocks",
            || get(apps::section_apps),
        )
        .for_members(),
        route(
            "GET",
            "/api/v1/sections/{id}/data",
            Api,
            "What a personal section shows (finance...), as typed JSON, to whom its audience and readers admit; 404 for anyone else; never logged",
            || get(personal::data),
        )
        .for_members(),
        route(
            "GET",
            "/api/v1/sections/{id}/screen",
            Api,
            "A section's screen as blocks, translated: what it shows first, then its apps; 404 for a section the caller does not see",
            || get(personal::screen),
        )
        .for_members(),
        route(
            "GET",
            "/api/v1/apps/installed",
            Api,
            "Every installed app: its manifest, state, grants and health",
            || get(apps::list),
        ),
        route(
            "POST",
            "/api/v1/apps/installed",
            Api,
            "Install an app (endpoint or manifest, grants); operators; audited; answers its secret once",
            || post(apps::install),
        )
        .with(Access::Act),
        route(
            "GET",
            "/api/v1/apps/installed/{id}",
            Api,
            "One installed app and every manifest it was installed with",
            || get(apps::detail),
        ),
        route(
            "PUT",
            "/api/v1/apps/installed/{id}",
            Api,
            "Update an app to a newer manifest, or change its grants; operators; audited",
            || put(apps::update),
        )
        .with(Access::Act),
        route(
            "DELETE",
            "/api/v1/apps/installed/{id}",
            Api,
            "Remove an app; operators; audited",
            || delete(apps::remove),
        )
        .with(Access::Act),
        route(
            "POST",
            "/api/v1/apps/installed/{id}/enable",
            Api,
            "Enable an app; operators; audited",
            || post(apps::enable),
        )
        .with(Access::Act),
        route(
            "POST",
            "/api/v1/apps/installed/{id}/disable",
            Api,
            "Disable an app: kept, but never contacted nor shown; operators; audited",
            || post(apps::disable),
        )
        .with(Access::Act),
        route(
            "GET",
            "/api/v1/apps/installed/{id}/screens/{widget}",
            Api,
            "One widget of an app as blocks (?item= names one thing of a list), read from the app as untrusted data",
            || get(apps::screen),
        )
        .for_members(),
        route(
            "GET",
            "/api/v1/apps/installed/{id}/pictures/{picture}",
            Api,
            "A picture an app shows in a card, asked of the app for the person who looks and kept nowhere: JPEG, PNG or WebP of at most 2 MiB, by its bytes; 404 otherwise",
            || get(apps::picture),
        )
        .for_members(),
        route(
            "POST",
            "/api/v1/apps/installed/{id}/actions/{action}",
            Api,
            "Run an app's action it was granted (params): an operator, whom a rule lets operate the app, or a viewer when the app declares it for members (a member runs it with `/api/v1/actions/{id}`); audited",
            || post(apps::action),
        )
        .with(Access::Act),
        route(
            "GET",
            "/api/v1/apps/search",
            Api,
            "Ask every app that offers search (q)",
            || get(apps::search),
        )
        .for_members(),
        route(
            "GET",
            "/api/v1/apps/requests",
            Api,
            "The installed apps' requests that wait for the caller: the app, what is asked, since when, and where it opens; a program's credential reads none",
            || get(apps::requests),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/api/v1/apps/self/capabilities/{capability}",
            Api,
            "An app reads back a capability it was granted, with its own secret",
            || get(apps::read_capability),
        )
        .with(Access::App),
        route(
            "GET",
            "/api/v1/events",
            Api,
            "A page of the event log (after, limit)",
            || get(apps::events),
        ),
        route(
            "GET",
            "/api/v1/events/stream",
            Api,
            "The events as they happen, as server-sent events (Last-Event-ID or after)",
            || get(apps::stream),
        ),
        route(
            "GET",
            "/api/v1/notifications",
            Api,
            "The caller's notifications, newest first, and how many are unread (unread, limit)",
            || get(apps::notifications),
        )
        .with(Access::Act)
        // Each person reads only their own: a member is told there
        // of a device let in as them (ADR 44).
        .for_members(),
        route(
            "POST",
            "/api/v1/notifications/read",
            Api,
            "Mark one of the caller's notifications read (id), or all of them",
            || post(apps::mark_read),
        )
        .with(Access::Act)
        // Each person reads only their own: a member is told there
        // of a device let in as them (ADR 44).
        .for_members(),
        route(
            "GET",
            "/api/v1/notifications/subscriptions",
            Api,
            "The topics the caller subscribed to",
            || get(apps::subscriptions),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "PUT",
            "/api/v1/notifications/subscriptions",
            Api,
            "Replace the topics the caller subscribed to (topics), each one whose events they may read; nothing by default",
            || put(apps::subscribe),
        )
        .with(Access::Act)
        // The use case refuses a topic whose events they could not read.
        .for_members(),
        route(
            "GET",
            "/api/v1/menu",
            Api,
            "The caller's menu: the places they are shown, in groups by what a person does, as they arranged them (ADR 92)",
            || get(shell::get_menu),
        )
        .for_members(),
        route(
            "GET",
            "/api/v1/shell/prefs",
            Api,
            "The caller's own shell preferences: theme, own themes, arrangement (ADR 27)",
            || get(shell::get_prefs),
        )
        .for_members(),
        route(
            "PUT",
            "/api/v1/shell/prefs",
            Api,
            "Replace the caller's shell preferences, read strictly by the core",
            || put(shell::put_prefs),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/api/v1/shell/themes",
            Api,
            "The built-in shell themes, accents and wallpapers",
            || get(shell::themes),
        )
        .for_members(),
        route(
            "POST",
            "/api/v1/shell/themes/check",
            Api,
            "Read a theme document, apply an accent or base, fix it if asked, and answer its contrast",
            || post(shell::check),
        )
        .for_members(),
        route(
            "POST",
            "/api/v1/ui/open",
            Api,
            "The screen of a place a screen leads to ({kind, ...} as a card or cell carried it), as generic blocks, translated: for any front end",
            || post(api::api_open),
        )
        .for_members(),
        route(
            "POST",
            "/api/v1/qr",
            Api,
            "The QR code of a text ({text}, at most 2 KiB) as {side, path}, for a front end that shows a secret once; nothing is logged or kept",
            || post(api::api_qr),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "POST",
            "/api/v1/commands",
            Api,
            "Run a screen's command or form ({command, fields?}) for any front end: answers where to go, or a screen to show (the form again, a result, a refusal); the use case checks the role and audits",
            || post(actions::api_command),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/api/v1/comms/channels",
            Api,
            "The channels of the communications layer: adapter, target (never a secret), and what their attempts did",
            || get(comms::channels),
        ),
        route(
            "GET",
            "/api/v1/comms/outbox/ui",
            Api,
            "The outbox as a screen of generic blocks (?state=), translated; subjects and sending again for operators",
            || get(comms::outbox_ui),
        ),
        route(
            "GET",
            "/api/v1/comms/outbox",
            Api,
            "The outbox, newest first (?state=, ?before=, ?limit=, at most 500); subjects only for operators",
            || get(comms::outbox),
        ),
        route(
            "POST",
            "/api/v1/comms/send",
            Api,
            "Send a message ({kind, priority?, recipient, subject, text, html?, dedup_key?}), routed by [comms]; operator only, audited",
            || post(comms::send),
        )
        .with(Access::Act),
        route(
            "POST",
            "/api/v1/comms/test",
            Api,
            "Send a test message through one channel ({channel, recipient?}), whatever the routes say; operator only, audited",
            || post(comms::test),
        )
        .with(Access::Act),
        route(
            "POST",
            "/api/v1/comms/outbox/{id}/retry",
            Api,
            "Send again a delivery that is dead or uncertain, knowing an uncertain one may arrive twice; operator only, audited",
            || post(comms::retry),
        )
        .with(Access::Act),
        route(
            "GET",
            "/api/v1/home",
            Api,
            "The smart home: areas, devices, state, battery, and the actions the caller may ask for on each (ADR 26)",
            || get(home::home),
        )
        .for_members(),
        route(
            "GET",
            "/api/v1/home/ui",
            Api,
            "The smart home as a screen of generic blocks, translated",
            || get(home::home_ui),
        )
        .for_members(),
        route(
            "POST",
            "/api/v1/home/actions",
            Api,
            "Act on one device ({device, action, value?, confirm?}): an operator, or a person [home] people names or a rule lets operate the home on what does not open it; only what [home] allow names, confirmed for what opens the home, audited",
            || post(home::act),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/api/v1/games",
            Api,
            "The game libraries: platforms, how many games each holds and their size, the newest games (ADR 26)",
            || get(games::games),
        )
        .for_members(),
        route(
            "GET",
            "/api/v1/games/ui",
            Api,
            "The game libraries as a screen of generic blocks, translated",
            || get(games::games_ui),
        )
        .for_members(),
        route(
            "GET",
            "/api/v1/games/library",
            Api,
            "A page of the games each library finds: ?search=, platform=, favourites=, playable=, offset=, limit= (at most 60) (ADR 50)",
            || get(games::library),
        )
        .for_members(),
        route(
            "GET",
            "/api/v1/games/library/ui",
            Api,
            "What a search of the game libraries found as a screen of generic blocks, each title a link to the game's page",
            || get(games::library_ui),
        )
        .for_members(),
        route(
            "GET",
            "/api/v1/games/{service}/{id}/cover",
            Api,
            "The cover the library holds of a game, through the server",
            || get(games::cover),
        )
        .for_members(),
        route(
            "GET",
            "/api/v1/games/{service}/covers",
            Api,
            "Up to 24 covers in one answer, as base64 (?ids=1,2), for a client that cannot point an image at the server",
            || get(games::covers),
        )
        .for_members(),
        route(
            "GET",
            "/api/v1/games/consoles",
            Api,
            "The consoles behind each video converter: the one chosen, the television's input of each, how the converter draws and whether the caller may change it (ADR 61)",
            || get(games::consoles),
        )
        .for_members(),
        route(
            "GET",
            "/api/v1/games/televisions",
            Api,
            "The televisions the caller may send a game to with games_send, the one used last first (ADR 50)",
            || get(games::televisions),
        )
        .for_members(),
        route(
            "GET",
            "/api/v1/games/sent",
            Api,
            "For the application of a television, with its own credential: the game sent to it that waits for an answer, if any (ADR 50)",
            || get(games::sent),
        )
        .for_members(),
        route(
            "POST",
            "/api/v1/games/sent/{id}",
            Api,
            "For the same television: what somebody there answered ({\"answer\": \"play\" or \"not_now\"}), then \"opened\" or \"not_opened\" (ADR 50)",
            || post(games::sent_answer),
        )
        .for_members(),
        route(
            "GET",
            "/api/v1/games/play",
            Api,
            "The games of the gaming computers, each once: the computers that have it, the one it would be played on now, and why, in the caller's language (ADR 50)",
            || get(gaming::games_to_play),
        )
        .for_members(),
        route(
            "GET",
            "/api/v1/games/computers",
            Api,
            "The gaming computers: off, free or busy, the apps declared, whether one is being woken and whether the caller may wake it or give it back (ADR 50)",
            || get(gaming::computers),
        )
        .for_members(),
        route(
            "GET",
            "/api/v1/games/computers/ui",
            Api,
            "The gaming computers as a screen of generic blocks, with Wake and Play",
            || get(gaming::computers_ui),
        )
        .for_members(),
        route(
            "GET",
            "/games/library",
            Page,
            "What the game libraries hold that matches (?search=, &platform=, &favourites=true, &playable=true, &offset=): posters, and the way on (ADR 50)",
            || get(pages::games_library),
        )
        .for_members(),
        route(
            "GET",
            "/games/computers/{id}/play",
            Page,
            "What to open on this device to play ?app=N of a gaming computer: it names the program, and no address or command (ADR 50)",
            || get(gaming::play),
        )
        .for_members(),
        route(
            "GET",
            "/games/play",
            Page,
            "One game of the gaming computers (?game=, and &computer= to change it): the computer it is played on and why, playing it, and giving the computer back (ADR 50)",
            || get(pages::games_play),
        )
        .for_members(),
        route(
            "GET",
            "/games/send",
            Page,
            "One thing to play (?source=, and &game= of a library or &app= of a computer): here, or on a television, and what became of the last time it was sent (ADR 50)",
            || get(pages::games_send),
        )
        .for_members(),
        route(
            "GET",
            "/games/converters/{id}",
            Page,
            "One video converter: what it says of itself, its consoles and, for whoever may change it, its settings (ADR 61)",
            || get(pages::games_converter),
        )
        .for_members(),
        route(
            "GET",
            "/api/v1/packages",
            Api,
            "Packages and images: each repository with the room it takes, what can be done there and when it was last read, and what takes most room (ADR 91)",
            || get(packages::packages),
        ),
        route(
            "GET",
            "/api/v1/packages/ui",
            Api,
            "The packages and images as a screen of generic blocks, translated",
            || get(packages::packages_ui),
        ),
        route(
            "GET",
            "/api/v1/packages/repositories/{repository}",
            Api,
            "One repository and what it holds: each thing with its versions, their size and what runs them",
            || get(packages::repository),
        ),
        route(
            "GET",
            "/api/v1/packages/repositories/{repository}/ways",
            Api,
            "The exact lines a device uses the repository with, for each system; with `package` (`kind:name`), for that thing",
            || get(packages::ways),
        ),
        route(
            "GET",
            "/api/v1/projects",
            Api,
            "The projects: each repository's roadmap, open issues with where they are, pull requests with their checks, releases, and what waits for the owner (ADR 37)",
            || get(projects::projects),
        )
        .for_members(),
        route(
            "GET",
            "/api/v1/projects/ui",
            Api,
            "The projects as a screen of generic blocks, translated: one sentence, what waits, one line per project",
            || get(projects::projects_ui),
        )
        .for_members(),
        route(
            "GET",
            "/api/v1/projects/{service}/{owner}/{name}",
            Api,
            "One project, read alone",
            || get(projects::project),
        )
        .for_members(),
        route(
            "GET",
            "/api/v1/files",
            Api,
            "The caller's roots of files: their own folders, then the ones shared with them, each with whether it answered (ADR 36)",
            || get(files::roots),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/api/v1/files/ui",
            Api,
            "The caller's roots of files as a screen of generic blocks, translated",
            || get(files::roots_ui),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/api/v1/files/search",
            Api,
            "Search the caller's folders by name (q=...; source= for one of them; view=ui for a screen), within depth, entries, results and time",
            || get(files::search),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/api/v1/files/archive",
            Api,
            "One zip of chosen files and folders of the caller's sources (source= and path= for each), made as it is sent and never kept on disk (ADR 93)",
            || get(files::archive),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "PUT",
            "/api/v1/files/sent",
            Api,
            "A photograph or a file for a field of an app's form (action=, field=; the raw body), passed to the app as it comes and kept nowhere here; answers the app's handle for it; audited",
            || put(apps::send_file),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/api/v1/files/recent",
            Api,
            "What the caller last did with their files through paapeOS (limit=), the newest first, only what is still there (ADR 93)",
            || get(files_write::recent),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/api/v1/files/{source}",
            Api,
            "One page of a folder of the caller's source (path=, offset=, limit=; sort= name, modified, size or kind, dir=desc; only= folders, pictures, videos, sound or documents; view=ui for a screen); someone else's is 404",
            || get(files::folder),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/api/v1/files/{source}/item",
            Api,
            "One entry of the caller's source (path=), and for a file how it is served, read from its bytes (view=ui for a screen)",
            || get(files::item),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/api/v1/files/{source}/content",
            Api,
            "A file of the caller's source (path=), streamed with one Range; shown only for a short list of types, else downloaded (download=1 always)",
            || get(files::content),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/api/v1/files/{source}/thumb",
            Api,
            "A small picture of a picture of the caller's source (path=, size= for its longest side: 160, 320 or 640), made by the server; 415 for any other file (ADR 93)",
            || get(files_write::thumb),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/api/v1/files/{source}/trash",
            Api,
            "What the trash of the caller's source holds (offset=, limit=), the newest first: what it was, who threw it away and until when it is kept (ADR 93)",
            || get(files_write::trash),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/api/v1/files/{source}/uploads",
            Api,
            "The caller's uploads to the source that did not end (ADR 93)",
            || get(files_write::uploads),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/api/v1/files/{source}/uploads/{upload}",
            Api,
            "How far one of the caller's uploads got: where its next part starts (ADR 93)",
            || get(files_write::upload),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "PUT",
            "/api/v1/files/{source}/uploads/{upload}",
            Api,
            "The next part of an upload (offset=; the raw body, at most 32 MiB); what came of a part that was cut is kept, and 409 says to ask where to go on (ADR 93)",
            || put(files_write::upload_part),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/api/v1/messages",
            Api,
            "The caller's own inboxes: conversations, unread, the newest message; nobody else's, operators included (ADR 26)",
            || get(messages::list),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/api/v1/messages/ui",
            Api,
            "The caller's own messages as a screen of generic blocks, translated",
            || get(messages::list_ui),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/api/v1/messages/{inbox}/thread",
            Api,
            "One conversation of the caller's inbox (?conversation=) with its newest messages; none of an encrypted one",
            || get(messages::thread),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/api/v1/messages/{inbox}/thread/ui",
            Api,
            "One conversation of the caller's inbox (?conversation=) as a screen",
            || get(messages::thread_ui),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "POST",
            "/api/v1/messages/{inbox}/read",
            Api,
            "Mark a conversation of the caller's inbox read ({conversation, message?}); audited without content",
            || post(messages::read),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "POST",
            "/api/v1/messages/{inbox}/reply",
            Api,
            "Reply in a conversation of the caller's inbox ({conversation, text}); refused when it is encrypted; audited without content",
            || post(messages::reply),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/api/v1/updates/programs",
            Api,
            "The programs this server keeps for the network's devices (ADR 59): each one's version, page and files",
            || get(updates::programs),
        )
        .for_members(),
        route(
            "GET",
            "/api/v1/updates/programs/{key}",
            Api,
            "One program the server keeps; 404 when it keeps no such one",
            || get(updates::program),
        )
        .for_members(),
        route(
            "GET",
            "/api/v1/updates/programs/{key}/files/{platform}",
            Api,
            "The file of a kept program for one platform, as a download; 404 when there is none",
            || get(updates::program_file),
        )
        .for_members(),
        route(
            "GET",
            "/api/v1/updates",
            Api,
            "Updates (ADR 34): whether they are on, the next window and night, and the last scan: every item, what it could become, its advisories and the decision",
            || get(updates::overview),
        ),
        route(
            "GET",
            "/api/v1/updates/ui",
            Api,
            "Updates as a screen of generic blocks, translated",
            || get(updates::ui),
        ),
        route(
            "GET",
            "/api/v1/updates/runs",
            Api,
            "The runs of updates, newest first ({item, limit} in the query)",
            || get(updates::runs),
        ),
        route(
            "GET",
            "/api/v1/study",
            Api,
            "The caller's own study decks: cards, how many are due and new, how many were answered today, the next review (ADR 26)",
            || get(study::study),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/api/v1/study/ui",
            Api,
            "The caller's study decks as a screen of generic blocks, translated",
            || get(study::study_ui),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "POST",
            "/api/v1/study/decks",
            Api,
            "Make a study deck ({name}) for the caller",
            || post(study::create_deck),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "DELETE",
            "/api/v1/study/decks/{id}",
            Api,
            "Remove one of the caller's decks and its cards",
            || delete(study::delete_deck),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/api/v1/study/decks/{id}/cards",
            Api,
            "Every card of one of the caller's decks, with its schedule",
            || get(study::cards),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "POST",
            "/api/v1/study/decks/{id}/cards",
            Api,
            "Add a card ({front, back}) to one of the caller's decks",
            || post(study::add_card),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/api/v1/study/decks/{id}/due",
            Api,
            "The cards of one of the caller's decks due now, longest overdue first, at most 50",
            || get(study::due),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/api/v1/study/decks/{id}/due/ui",
            Api,
            "The due cards of one of the caller's decks as a screen, fronts only",
            || get(study::due_ui),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "POST",
            "/api/v1/study/cards/{id}/review",
            Api,
            "Answer one of the caller's cards ({grade}: again, hard, good, easy); SM-2 sets when it comes back",
            || post(study::review),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "PUT",
            "/api/v1/study/cards/{id}",
            Api,
            "Change what one of the caller's cards asks and answers ({front, back}), keeping its schedule",
            || put(study::update_card),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "DELETE",
            "/api/v1/study/cards/{id}",
            Api,
            "Remove one of the caller's cards",
            || delete(study::delete_card),
        )
        .with(Access::Act)
        .for_members(),
        route(
            "GET",
            "/api/v1/network/filters/{id}",
            Api,
            "One DNS filter in detail: state, counts, top blocked names, local records, allow and block lists, DHCP leases",
            || get(network::filter),
        ),
        route(
            "GET",
            "/api/v1/network/firewalls/{id}",
            Api,
            "One firewall, read only: what is open to the outside, zones, rules, port forwards, DHCP leases and certificates",
            || get(network::firewall),
        ),
        route(
            "GET",
            "/api/v1/network/access/{id}",
            Api,
            "One way into the lab from outside: its devices (online, last seen) and whether it can work from outside, with why not",
            || get(network::access),
        ),
        route(
            "GET",
            "/api/v1/network/filters/{id}/queries",
            Api,
            "What each device asked the filter for (?limit=, at most 200): operator only, off unless [network] query_log = true, audited",
            || get(network::queries),
        )
        .with(Access::Act),
        route(
            "POST",
            "/api/v1/network/actions",
            Api,
            "Act on a network service ({action: {action, source, ...}, confirm: true}): pause or resume filtering, add or remove a local record, allow, block or unlist a name, enrol (only with [network] remote_access; its configuration is shown once, never kept) or revoke a device; an operator, or whom a rule lets operate the source; audited",
            || post(network::act),
        )
        .with(Access::Act),
        route(
            "POST",
            "/api/v1/pool/enrolments",
            Api,
            "A single-use enrolment token for a machine to join the pool ({ttl_seconds?, note?}); operator only, audited",
            || post(pool::create_enrolment),
        )
        .with(Access::Act),
        route(
            "GET",
            "/api/v1/pool/machines",
            Api,
            "Machines of the pool: what each is, connectivity, live load and free capacity",
            || get(pool::machines),
        ),
        route(
            "GET",
            "/api/v1/pool/machines/{id}",
            Api,
            "One machine of the pool",
            || get(pool::machine_view),
        ),
        route(
            "DELETE",
            "/api/v1/pool/machines/{id}",
            Api,
            "Remove a machine and revoke its credential; what it ran becomes uncertain; operator only, audited",
            || delete(pool::remove_machine),
        )
        .with(Access::Act),
        route(
            "POST",
            "/api/v1/pool/machines/{id}/drain",
            Api,
            "Drain a machine ({drain: true}) or let it take work again ({drain: false}); operator only, audited",
            || post(pool::drain),
        )
        .with(Access::Act),
        route(
            "PUT",
            "/api/v1/pool/machines/{id}/labels",
            Api,
            "Replace a machine's operator labels ({labels}); self.* labels come from the machine; operator only, audited",
            || put(pool::labels),
        )
        .with(Access::Act),
        route(
            "POST",
            "/api/v1/tasks",
            Api,
            "Submit a task under a [pool.profiles] profile: it declares what it needs, the scheduler picks the machine; operator only, audited",
            || post(pool::submit),
        )
        .with(Access::Act),
        route(
            "GET",
            "/api/v1/tasks",
            Api,
            "Tasks, newest first (?active=true, ?before=<id>, ?limit=, at most 500); sensitive values redacted",
            || get(pool::tasks),
        ),
        route(
            "GET",
            "/api/v1/tasks/{id}",
            Api,
            "One task, its attempts, and what the scheduler thought of every machine",
            || get(pool::task),
        ),
        route(
            "GET",
            "/api/v1/tasks/{id}/logs",
            Api,
            "A task's output, oldest first (?after_generation=&after_seq=, ?limit=, at most 1000); sensitive values redacted",
            || get(pool::task_logs),
        ),
        route(
            "GET",
            "/api/v1/tasks/{id}/artifacts",
            Api,
            "The files a task's attempts left, oldest attempt first, with their size and SHA-256 (ADR 29)",
            || get(pool::artifacts),
        ),
        route(
            "GET",
            "/api/v1/tasks/{id}/artifacts/{generation}/{*name}",
            Api,
            "One complete artifact, as a download",
            || get(pool::artifact),
        ),
        route(
            "POST",
            "/api/v1/tasks/{id}/cancel",
            Api,
            "Cancel a task; one that runs stops when its machine confirms; operator only, audited",
            || post(pool::cancel),
        )
        .with(Access::Act),
        route(
            "POST",
            "/api/v1/tasks/{id}/retry",
            Api,
            "Run again a task whose last attempt is uncertain, knowing it may run twice; operator only, audited",
            || post(pool::retry),
        )
        .with(Access::Act),
        route(
            "PUT",
            "/api/v1/pool/bundles/{digest}",
            Api,
            "A piece of an input bundle, named sha256:<hex> (?offset=, &last=true with the last), at most 1 MiB; operator only, audited",
            || put(pool::put_bundle),
        )
        .with(Access::Act),
        route(
            "GET",
            "/api/v1/pool/bundles",
            Api,
            "The input bundles the server keeps, with their size and whether they are complete",
            || get(pool::bundles),
        ),
        route(
            "DELETE",
            "/api/v1/pool/bundles/{digest}",
            Api,
            "Remove an input bundle no unfinished task names; operator only, audited",
            || delete(pool::delete_bundle),
        )
        .with(Access::Act),
        route(
            "POST",
            "/api/v1/pool/join",
            Api,
            "A machine joins with an enrolment token and gets its own credential, shown once",
            || post(pool::join),
        )
        .with(Access::Public),
        route(
            "POST",
            "/api/v1/pool/session",
            Api,
            "The machine's agent started: a new incarnation; what the previous start held is settled",
            || post(pool::session),
        )
        .with(Access::Machine),
        route(
            "POST",
            "/api/v1/pool/heartbeat",
            Api,
            "The machine's load and the attempts it holds; renews leases, names what to kill or cancel",
            || post(pool::heartbeat),
        )
        .with(Access::Machine),
        route(
            "POST",
            "/api/v1/pool/work",
            Api,
            "Long poll for an attempt to run on this machine (at most [pool.timing] poll_seconds)",
            || post(pool::work),
        )
        .with(Access::Machine),
        route(
            "POST",
            "/api/v1/pool/attempts/start",
            Api,
            "May the machine run the attempt it fetched now; its lease starts",
            || post(pool::start),
        )
        .with(Access::Machine),
        route(
            "POST",
            "/api/v1/pool/attempts/logs",
            Api,
            "Output of the machine's current attempt, in numbered pieces",
            || post(pool::logs),
        )
        .with(Access::Machine),
        route(
            "PUT",
            "/api/v1/pool/attempts/artifacts",
            Api,
            "A piece of a file the machine's current attempt left (?task=&generation=&machine=&incarnation=&name=&offset=, &sha256= with the last), at most 1 MiB",
            || put(pool::put_artifact),
        )
        .with(Access::Machine),
        route(
            "GET",
            "/api/v1/pool/attempts/bundles/{digest}",
            Api,
            "An input bundle named by the machine's current attempt, as a download",
            || get(pool::attempt_bundle),
        )
        .with(Access::Machine),
        route(
            "POST",
            "/api/v1/pool/attempts/report",
            Api,
            "How the machine's current attempt ended",
            || post(pool::report),
        )
        .with(Access::Machine),
        route(
            "POST",
            "/mcp",
            Mcp,
            "Model Context Protocol over HTTP: one JSON-RPC message per request",
            || post(mcp::post),
        )
        .for_members(),
        route(
            "GET",
            "/shell",
            Page,
            "The visual shell: desktop and phone, drawn from the API (ADR 27)",
            || get(shell::shell_page),
        )
        .for_members(),
        route(
            "GET",
            "/shell/theme.css",
            Page,
            "The caller's shell theme as style variables",
            || get(shell::theme_stylesheet),
        )
        .for_members(),
        route(
            "GET",
            "/shell/figure",
            Page,
            "The figure of a screen the caller may see, as SVG (?module=, ?app=&screen=&item=, ?machine=&measure=, ?repository=&package=, or of their home the ring, ?home=ring, and the glasses as a piece of the page, ?home=glasses; &frame=phone, wide or mini, and for a wide one the box it is shown in, &w=&h=); 404 when it has none (ADR 88)",
            || get(shell::figure),
        )
        .for_members(),
        route(
            "GET",
            "/theme.css",
            System,
            "The theme of every page outside the shell as style variables: the caller's, or the server's for nobody (?base=light or dark: the plain ones)",
            || get(shell::page_stylesheet),
        ),
        route(
            "GET",
            "/shell/wallpapers/night-city.webp",
            System,
            "The city behind the pages of signing in, served whether or not the shell is on",
            || get(system::night_city),
        )
        .with(Access::Public),
        route(
            "GET",
            "/shell/wallpapers/{file}",
            System,
            "A built-in wallpaper of the shell, drawn as SVG",
            || get(shell::wallpaper),
        ),
        route(
            "GET",
            "/shell/assets/{file}",
            System,
            "The shell's scripts, stylesheets, the picture behind its launcher and the map of its lens",
            || get(shell::asset),
        ),
        route(
            "GET",
            "/shell/logos/{file}",
            System,
            "A logo of the dashboard-icons collection (Apache-2.0), for the shell and the pages",
            || get(shell::logo),
        ),
        // Answered outside the layers of the other routes (`crate::router`).
        route(
            "GET",
            forward_auth::CHECK_PATH,
            System,
            "Asked by a reverse proxy: whether the request it holds (X-Forwarded-*, Cookie) may go on to its application; 200, a redirect to sign in, 401 or 403",
            || get(forward_auth::check),
        ),
        // Answered outside those layers too: the programs that ask bring
        // secrets of their own.
        route(
            "GET",
            paths::DISCOVERY,
            System,
            "OpenID Connect discovery, for the applications of `[openid_provider]`",
            || get(openid::discovery),
        ),
        route(
            "GET",
            paths::KEYS,
            System,
            "The public keys that ID tokens are signed with",
            || get(openid::keys),
        ),
        route(
            "POST",
            paths::TOKEN,
            System,
            "An application changes a code for an ID token and an access token (form: grant_type, code, redirect_uri, code_verifier; its secret in Authorization: Basic or in the form)",
            || post(openid::token),
        ),
        route(
            "GET",
            paths::USERINFO,
            System,
            "Who signed in, for the access token of an application",
            || get(openid::userinfo),
        ),
        route(
            "POST",
            paths::USERINFO,
            System,
            "Who signed in, for the access token of an application",
            || post(openid::userinfo),
        ),
        route("GET", "/healthz", System, "Liveness probe", || {
            get(system::healthz)
        }),
        route("GET", "/tv/", System, "Television client served from this server's own origin", || {
            get(system::tv_index)
        }),
        route("GET", "/tv/{file}", System, "A fixed television client asset", || {
            get(system::tv_asset)
        }),
        route(
            "GET",
            "/assets/{file}",
            System,
            "Files of the web interface: app.css, pwa.js, those of the sign-in pages, icon.svg and the app icons",
            || get(system::asset),
        ),
        route(
            "GET",
            "/manifest.webmanifest",
            System,
            "Web app manifest, to install the interface as an app",
            || get(system::manifest),
        ),
        route(
            "GET",
            "/sw.js",
            System,
            "Service worker: keeps the offline page and the interface's files, never data",
            || get(system::service_worker),
        ),
        route(
            "GET",
            "/install",
            System,
            "The install script for Linux and macOS, filled in from a release whose signature this server checked (ADR 43)",
            || get(install::unix),
        ),
        route(
            "GET",
            "/install.ps1",
            System,
            "The install script for Windows PowerShell, filled in from a release whose signature this server checked (ADR 43)",
            || get(install::windows),
        ),
        route(
            "GET",
            "/offline",
            System,
            "What the installed app shows when the server cannot be reached",
            || get(pages::offline),
        ),
    ]
}

/// The catalog as `/api/v1/routes` serves it: a list of objects with
/// `method`, `path`, `kind`, `access` and `summary`, and `deprecated`
/// (`since`, `removed_in`) for a route on its way out.
pub fn as_json() -> Value {
    catalog()
        .iter()
        .map(|route| {
            let mut entry = json!({
                "method": route.method,
                "path": route.path,
                "kind": route.kind.slug(),
                "access": route.access.slug(),
                "members": route.members,
                "summary": route.summary,
            });
            if let Some(deprecation) = route.deprecated {
                entry["deprecated"] = json!({
                    "since": deprecation.since,
                    "removed_in": deprecation.removed_in,
                });
            }
            entry
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn person_names_are_valid_settings_paths() {
        use paapeos_core::settings::SettingsPart;
        assert_eq!(
            target_path(&Target::Settings {
                part: SettingsPart::People,
                item: Some("Ana_S.2".into())
            })
            .as_deref(),
            Some("/settings/people/Ana_S.2")
        );
        assert!(target_path(&Target::Settings {
            part: SettingsPart::People,
            item: Some("../other".into())
        })
        .is_none());
    }

    #[test]
    fn every_module_has_its_own_page_in_the_catalog() {
        let pages: Vec<&str> = catalog()
            .iter()
            .filter(|route| route.kind == Kind::Page)
            .map(|route| route.path)
            .collect();
        let mut paths: Vec<&str> = Module::ALL.iter().map(|m| page_path(*m)).collect();
        for path in &paths {
            assert!(pages.contains(path), "{path} is not a page route");
        }
        paths.sort_unstable();
        paths.dedup();
        assert_eq!(paths.len(), Module::ALL.len());
    }

    #[test]
    fn every_deprecation_gives_two_minor_versions() {
        for route in catalog() {
            if let Some(deprecation) = route.deprecated {
                assert!(
                    deprecation.is_long_enough(),
                    "{} {} is removed too soon",
                    route.method,
                    route.path
                );
            }
        }
    }

    #[test]
    fn a_deprecated_route_says_so_in_the_catalog() {
        let route = route("GET", "/api/v1/old", Kind::Api, "Old", || {
            get(system::healthz)
        })
        .deprecated("0.11.0", "0.13.0");
        assert_eq!(
            route.deprecated,
            Some(Deprecation {
                since: "0.11.0",
                removed_in: "0.13.0"
            })
        );
        assert_eq!(route.deprecated.unwrap().headers()[2].1, "0.13.0");
    }
}
