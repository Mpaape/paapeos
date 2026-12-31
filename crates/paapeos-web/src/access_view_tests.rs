//! What a caller may not reach is in no answer (ADR 49): every route of the
//! catalog and every MCP tool, walked as somebody a service is hidden from.
//! A child of `session_tests`, whose helpers it uses.

use super::*;
use crate::access_view::Views;
use futures::future::join_all;
use paapeos_core::access::AccessPolicy;
use paapeos_core::async_trait;
use paapeos_core::credentials::ActorKind;
use paapeos_core::settings::{Policy, Version};
use paapeos_providers::http::HttpSettings;
use paapeos_providers::registry;
use serde_json::json;

const MEMBER: &str = "paapeos_member-token-0123456789abcdef";
/// In the id, the name and the address of each hidden service.
const MARK: &str = "secret-7q";

/// Applies nothing: the settings are only read here.
struct Nothing;

#[async_trait]
impl paapeos_app::settings::Apply for Nothing {
    async fn prepare(
        &self,
        _: &toml::Table,
    ) -> Result<Box<dyn paapeos_app::settings::Prepared>, String> {
        Err("not here".into())
    }
    async fn probe(
        &self,
        _: &toml::Table,
        _: &str,
    ) -> Result<paapeos_app::settings::Probe, String> {
        Err("not here".into())
    }
}

/// One service and one link everybody reads; hidden services of many kinds
/// with a link and an agent at their addresses, and a hidden link.
fn file() -> String {
    let mut raw = String::from(
        "[[services]]\nid = \"wiki\"\nadapter = \"web\"\nurl = \"http://127.0.0.1:1/wiki\"\n\
         category = \"apps\"\n\
         [[apps]]\nname = \"Shared link\"\nurl = \"http://127.0.0.1:1/shared\"\n",
    );
    for adapter in [
        "web",
        "prometheus",
        "alertmanager",
        "gatus",
        "kubernetes",
        "longhorn",
        "openai",
        "vaultwarden",
        "forgejo",
        "plex",
        "sonarr",
        "seerr",
        "prowlarr",
        "bazarr",
        "speedtest-tracker",
        "firefly-iii",
        "kavita",
        "miniflux",
        "home-assistant",
        "romm",
        "comfyui",
        "adguard",
        "tailscale",
        "traefik",
    ] {
        let needs = registry::adapters()
            .into_iter()
            .find(|info| info.name == adapter);
        let Some(info) = needs else { continue };
        let token = if info.token == paapeos_core::service::TokenUse::None {
            ""
        } else {
            "token_file = \"/run/none\"\n"
        };
        raw.push_str(&format!(
            "[[services]]\nid = \"{MARK}-{adapter}\"\nname = \"{MARK} {adapter}\"\n\
             adapter = \"{adapter}\"\nurl = \"http://127.0.0.1:1/{MARK}-{adapter}\"\n\
             category = \"apps\"\n{token}"
        ));
    }
    raw.push_str(&format!(
        "[[apps]]\nname = \"Their page\"\nurl = \"http://127.0.0.1:1/{MARK}-web/page\"\n\
         [[apps]]\nname = \"{MARK} link\"\nurl = \"http://127.0.0.1:1/{MARK}-link\"\n\
         [[agents]]\nname = \"helper\"\nurl = \"http://127.0.0.1:1/{MARK}-web/agent\"\n"
    ));
    raw
}

/// Hides every service and link with the mark from everybody but `phone`.
fn rules() -> String {
    let config = Config::from_toml(&file()).unwrap();
    let mut raw = format!("[links.{MARK}-link]\npeople = {{ phone = \"open\" }}\n");
    for service in &config.services {
        if service.id.starts_with(MARK) {
            raw.push_str(&format!(
                "[services.{}]\npeople = {{ phone = \"operate\" }}\n",
                service.id
            ));
        }
    }
    raw
}

/// The state of a lab of [`file`] with the rules `rules`.
fn state(store: &Arc<MemoryStore>, rules: &str) -> AppState {
    let config = Config::from_toml(&file()).unwrap();
    let (providers, services) = registry::build(&config.services, &HttpSettings::default())
        .unwrap_or_else(|error| panic!("{error}"));
    let mut version = Version::empty();
    version.version = 1;
    version.by = "phone".into();
    version.keys = vec![format!("services.{MARK}-web"), "server.shell".into()];
    let settings = paapeos_app::settings::Settings::new(
        store.clone(),
        store.clone(),
        toml::from_str(&file()).unwrap(),
        Policy::default(),
        Arc::new(Nothing),
        version,
        Some(format!("service \"{MARK}-web\" is not valid")),
    );
    let service = Service::new(
        providers,
        config.declared_apps(),
        Duration::from_millis(200),
    )
    .with_services(services)
    .with_agents(config.agents.clone())
    .with_audit(store.clone())
    .with_history(store.clone(), Some(Duration::from_secs(60)))
    .with_settings(Arc::new(settings))
    .with_access(toml::from_str::<AccessPolicy>(rules).unwrap());
    let tokens = auth_toml(&[
        ("phone", "operator", OPERATOR),
        ("tv", "viewer", VIEWER),
        ("kid", "member", MEMBER),
    ]);
    AppState {
        service: Arc::new(service),
        adapters: registry::adapters(),
        config,
        server: ServerSettings {
            shell: true,
            ..ServerSettings::default()
        },
        auth: Auth::from_settings(&toml::from_str(&tokens).unwrap())
            .unwrap()
            .with_sessions(store.clone(), store.clone(), true)
            .with_credentials(store.clone(), store.clone()),
        i18n: I18n::load().unwrap(),
        sections: SectionCatalog::default(),
        version: "test",
    }
}

fn server_with_rules(rules: &str) -> Router {
    router(state(&Arc::new(MemoryStore::default()), rules))
}

/// `path` with its first parameter filled with `first`, the others with
/// `1`; a module's name where it takes one.
fn filled(path: &str, first: &str) -> String {
    let mut first = Some(first);
    path.split('/')
        .map(|part| {
            if part == "{module}" {
                "infra"
            } else if part.starts_with('{') {
                first.take().unwrap_or("1")
            } else {
                part
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// The answer to a GET, `None` for a stream that does not end.
async fn get_as(server: &Router, path: &str, token: &str) -> Option<Answer> {
    let bearer = format!("Bearer {token}");
    let headers = [("authorization", bearer.as_str())];
    tokio::time::timeout(
        Duration::from_secs(20),
        call(server, "GET", path, &headers, ""),
    )
    .await
    .ok()
}

/// Every GET route of the catalog, but the streams of events.
fn reads() -> Vec<&'static str> {
    routes::catalog()
        .iter()
        .filter(|route| route.method == "GET" && !route.path.ends_with("/stream"))
        .map(|route| route.path)
        .collect()
}

#[tokio::test]
async fn no_route_names_a_service_hidden_from_the_reader() {
    let server = server_with_rules(&rules());
    let walk = |token: &'static str| {
        let server = &server;
        async move {
            let answers = reads().into_iter().map(|path| async move {
                let path = filled(path, "1");
                let answer = get_as(server, &path, token).await;
                let answer = answer.unwrap_or_else(|| panic!("{path} did not end"));
                (path, answer.body.to_lowercase().contains(MARK))
            });
            let named = join_all(answers).await;
            named
                .into_iter()
                .filter_map(|(path, named)| named.then_some(path))
                .collect::<Vec<String>>()
        }
    };
    // Who it is granted to finds it in all these, so the walk would see it.
    let granted = walk(OPERATOR).await;
    for path in [
        "/api/v1/services",
        "/api/v1/apps",
        "/api/v1/agents",
        "/api/v1/context",
        "/context.md",
        "/api/v1/infra/topology",
        "/api/v1/settings",
        "/services",
        "/apps",
        "/shell",
    ] {
        assert!(
            granted.iter().any(|one| one == path),
            "{path} does not name it to its own reader: {granted:?}"
        );
    }
    assert_eq!(walk(VIEWER).await, Vec::<String>::new());
    assert_eq!(walk(MEMBER).await, Vec::<String>::new());
    // The settings' parts, which the walk only knows by a wrong name.
    for part in [
        "services",
        "network",
        "certificates",
        "history",
        "interface",
    ] {
        let path = format!("/settings/{part}");
        let answer = get_as(&server, &path, VIEWER).await.unwrap();
        assert_eq!(answer.status, StatusCode::OK, "{path}");
        assert!(!answer.body.contains(MARK), "{path}");
    }
    let shared = get_as(&server, "/api/v1/services", VIEWER).await.unwrap();
    assert!(shared.body.contains("\"wiki\""), "{}", shared.body);
}

#[tokio::test]
async fn a_hidden_id_answers_as_one_that_does_not_exist() {
    let server = server_with_rules(&rules());
    let (hidden, absent) = (format!("{MARK}-plex"), "absent-0z-plex");
    let mut asked = 0;
    for path in reads().into_iter().filter(|path| path.contains('{')) {
        let (hidden_path, absent_path) = (filled(path, &hidden), filled(path, absent));
        if hidden_path == absent_path {
            continue;
        }
        asked += 1;
        let one = get_as(&server, &hidden_path, VIEWER).await.unwrap();
        let other = get_as(&server, &absent_path, VIEWER).await.unwrap();
        assert_eq!(one.status, other.status, "{path}");
        assert_eq!(one.body.replace(&hidden, absent), other.body, "{path}");
    }
    assert!(asked > 20, "{asked}");
    let path = format!("/api/v1/history/{hidden}");
    assert_eq!(
        get_as(&server, &path, VIEWER).await.unwrap().status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get_as(&server, &path, OPERATOR).await.unwrap().status,
        StatusCode::OK
    );
}

async fn mcp(server: &Router, token: &str, method: &str, params: Value) -> Answer {
    let bearer = format!("Bearer {token}");
    call(
        server,
        "POST",
        "/mcp",
        &[
            ("authorization", bearer.as_str()),
            ("content-type", "application/json"),
            ("accept", "application/json, text/event-stream"),
        ],
        &json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }).to_string(),
    )
    .await
}

#[tokio::test]
async fn no_mcp_tool_names_a_service_hidden_from_the_reader() {
    let server = server_with_rules(&rules());
    let list = mcp(&server, VIEWER, "tools/list", json!({})).await.json();
    let tools: Vec<String> = list["result"]["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .map(|tool| tool["name"].as_str().unwrap().to_string())
        .collect();
    assert!(tools.len() > 20, "{tools:?}");
    for (token, seen) in [(OPERATOR, true), (VIEWER, false)] {
        let mut named = Vec::new();
        for tool in &tools {
            let params = json!({ "name": tool, "arguments": {} });
            let answer = mcp(&server, token, "tools/call", params).await;
            if answer.body.to_lowercase().contains(MARK) {
                named.push(tool.as_str());
            }
        }
        if seen {
            for tool in ["services", "apps", "topology", "lab_context"] {
                assert!(named.contains(&tool), "{tool}: {named:?}");
            }
        } else {
            assert!(named.is_empty(), "{named:?}");
        }
    }
}

/// A request as `identify` hands it on.
fn from(name: &str, role: Role, kind: ActorKind, owner: Option<&str>) -> Request<Body> {
    let mut request = Request::builder().uri("/").body(Body::empty()).unwrap();
    request.extensions_mut().insert(Caller {
        principal: Some(Principal {
            name: name.into(),
            role,
        }),
        kind: Some(kind),
        owner: owner.map(str::to_string),
        ..Caller::nobody(AuthMode::Token)
    });
    request
}

#[tokio::test]
async fn without_a_rule_the_same_state_is_served_and_equal_grants_share_a_view() {
    let store = Arc::new(MemoryStore::default());
    let whole = Arc::new(state(&store, ""));
    let views = Views::new(whole.clone());
    let person = |name, role| from(name, role, ActorKind::Person, None);
    for role in [Role::Viewer, Role::Operator] {
        assert!(Arc::ptr_eq(&views.state_for(&person("ana", role)), &whole));
    }

    let whole = Arc::new(state(&store, &rules()));
    let views = Views::new(whole.clone());
    let phone = person("phone", Role::Operator);
    assert!(Arc::ptr_eq(&views.state_for(&phone), &whole));
    let ana = views.state_for(&person("ana", Role::Viewer));
    assert!(!Arc::ptr_eq(&ana, &whole));
    assert!(Arc::ptr_eq(
        &ana,
        &views.state_for(&person("bo", Role::Operator))
    ));
    assert!(Arc::ptr_eq(&ana.service.root(), &whole.service));
    assert!(ana.config.services.iter().all(|one| one.id == "wiki"));
    assert!(ana.config.agents.is_empty() && ana.config.access.is_empty());
    assert_eq!(ana.config.apps.len(), 1);
    // A program has what its person has: a client always, an agent where
    // the rule says so; one of nobody, nothing.
    let client = |role| from("phone/tv", role, ActorKind::Client, Some("phone"));
    assert!(Arc::ptr_eq(
        &views.state_for(&client(Role::Operator)),
        &whole
    ));
    let reads = views.state_for(&client(Role::Viewer));
    let all = whole.service.registry().len();
    assert_eq!(reads.service.registry().len(), all);
    for owner in [Some("phone"), None] {
        let agent = from("bot", Role::Operator, ActorKind::Agent, owner);
        assert!(Arc::ptr_eq(&views.state_for(&agent), &ana));
    }
    // An app's own secret reads for nobody.
    let mut app = Request::builder().uri("/").body(Body::empty()).unwrap();
    app.extensions_mut().insert(Caller::nobody(AuthMode::Token));
    assert!(Arc::ptr_eq(&views.state_for(&app), &whole), "public pages");
    app.extensions_mut()
        .insert(crate::controllers::apps::AppSecret("x".into()));
    assert!(Arc::ptr_eq(&views.state_for(&app), &ana));
    let mut open = Request::builder().uri("/").body(Body::empty()).unwrap();
    open.extensions_mut().insert(Caller::nobody(AuthMode::Open));
    assert!(Arc::ptr_eq(&views.state_for(&open), &ana));
}

/// Notes the addresses it is asked for.
#[derive(Default)]
struct Asked(std::sync::Mutex<Vec<String>>);

#[async_trait]
impl paapeos_core::exposure::reach::PageProber for Asked {
    async fn probe(&self, url: &str) -> paapeos_core::exposure::reach::PageProbe {
        self.0.lock().unwrap().push(url.to_owned());
        paapeos_core::exposure::reach::PageProbe::default()
    }
}

/// The reading of Security takes seconds, and the one of the whole server is
/// not a person's: theirs is made behind their first page, of what they see.
#[tokio::test]
async fn a_view_reads_security_by_itself_for_who_may_open_it() {
    let store = Arc::new(MemoryStore::default());
    let asked = Arc::new(Asked::default());
    let mut whole = state(&store, &rules());
    let nothing = Service::new(Providers::default(), Vec::new(), Duration::ZERO);
    let service = std::mem::replace(&mut whole.service, Arc::new(nothing));
    let mut part =
        paapeos_app::security::SecurityPart::new(paapeos_core::exposure::Settings::default());
    part.prober = Some(asked.clone());
    let service = Arc::into_inner(service).expect("nobody else has it");
    whole.service = Arc::new(service.with_security(part));
    let whole = Arc::new(whole);

    let app = {
        let mut app = Request::builder().uri("/").body(Body::empty()).unwrap();
        app.extensions_mut().insert(Caller::nobody(AuthMode::Token));
        app.extensions_mut()
            .insert(crate::controllers::apps::AppSecret("x".into()));
        app
    };
    let _ = Views::new(whole.clone()).state_for(&app);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(asked.0.lock().unwrap().is_empty(), "an app opens no place");

    let views = Views::new(whole);
    let bo = from("bo", Role::Operator, ActorKind::Person, None);
    let view = views.state_for(&bo);
    let started = std::time::Instant::now();
    while asked.0.lock().unwrap().is_empty() {
        assert!(started.elapsed() < Duration::from_secs(20), "never read");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    // Who opens the place is given that reading, and nothing asks again.
    view.service.security().await;
    let _ = views.state_for(&bo);
    assert_eq!(*asked.0.lock().unwrap(), ["http://127.0.0.1:1/wiki"]);
}

#[tokio::test]
async fn an_operator_administers_in_settings_what_they_may_not_see() {
    let server = server_with_rules(&rules().replace("phone", "somebody"));
    let path = format!("/settings/services/{MARK}-web");
    let services = get_as(&server, "/api/v1/services", OPERATOR).await.unwrap();
    assert!(!services.body.contains(MARK));
    for path in [&path, "/api/v1/settings"] {
        let settings = get_as(&server, path, OPERATOR).await.unwrap();
        assert_eq!(settings.status, StatusCode::OK, "{path}");
        assert!(settings.body.contains(MARK), "{path}");
    }
    let viewer = get_as(&server, &path, VIEWER).await.unwrap();
    assert_eq!(viewer.status, StatusCode::NOT_FOUND);
}

/// A server with one media server, `films`, and the rules `rules`.
fn cinema(store: &Arc<MemoryStore>, rules: &str) -> Router {
    let mut state = state(store, "");
    let providers = Providers {
        media: vec![Sourced::new("films", Arc::new(MediaFixture))],
        ..Providers::default()
    };
    state.service = Arc::new(
        Service::new(providers, Vec::new(), Duration::from_millis(200))
            .with_audit(store.clone())
            .with_access(toml::from_str(rules).unwrap()),
    );
    router(state)
}

/// Lets a program of `phone` in, with the role viewer; its token.
async fn television(server: &Router) -> String {
    let code = ask_for_a_code(server, "media-tv").await;
    let approve = json!({"code": code["user_code"], "role": "viewer", "name": "media-tv"});
    let approved = device_post(server, "/api/v1/device/approve", OPERATOR, approve).await;
    assert_eq!(approved.status, StatusCode::OK, "{}", approved.body);
    let credential = poll(server, code["device_code"].as_str().unwrap()).await;
    credential.json()["access_token"]
        .as_str()
        .unwrap()
        .to_string()
}

#[tokio::test]
async fn media_plays_from_a_view_and_not_from_one_without_it() {
    let store = Arc::new(MemoryStore::default());
    let play = "/api/v1/media/catalog/media/play";
    let film = json!({"library": "1", "item": "2"});
    // Read alone, so this is a view and not the whole service.
    let server = cinema(&store, "[services.films]\npeople = { phone = \"read\" }\n");
    let token = television(&server).await;
    let ticket = device_post(&server, play, &token, film.clone()).await;
    assert_eq!(ticket.status, StatusCode::OK, "{}", ticket.body);
    let ticket = ticket.json();
    let (path, cookie) = (&ticket["path"], &ticket["cookie"]);
    let stream = call(
        &server,
        "GET",
        path.as_str().unwrap(),
        &[("cookie", cookie.as_str().unwrap())],
        "",
    )
    .await;
    assert_eq!(stream.status, StatusCode::OK, "{}", stream.body);
    assert_eq!(stream.body, "abcdefghij");

    // The same television, once its person is granted nothing of it.
    let server = cinema(&store, "[services.films]\npeople = { ana = \"read\" }\n");
    let catalog = get_as(&server, "/api/v1/media/catalog", &token)
        .await
        .unwrap();
    assert_eq!(catalog.status, StatusCode::OK, "{}", catalog.body);
    assert_eq!(catalog.json()["sources"], json!([]));
    let refused = device_post(&server, play, &token, film).await;
    assert_eq!(refused.status, StatusCode::NOT_FOUND, "{}", refused.body);
}

/// `films`, a media server, as an entry of the file.
const FILMS: &str = "[[services]]\nid = \"films\"\nadapter = \"plex\"\n\
                     url = \"http://127.0.0.1:1/films\"\ntoken_file = \"/run/films\"\n";
/// Who has the films: `phone`, and nobody else.
const FILMS_RULE: &str = "[services.films]\npeople = { phone = \"read\" }\n";

/// The state of a server of the file `file` with the rules `rules`, for the
/// sign-ins of `auth`: the films play while the file has them.
fn screening(store: &Arc<MemoryStore>, auth: &Auth, file: &str, rules: &str) -> AppState {
    let config = Config::from_toml(file).unwrap();
    let media = config
        .services
        .iter()
        .filter(|entry| entry.id == "films")
        .map(|entry| Sourced::new(entry.id.clone(), Arc::new(MediaFixture) as _))
        .collect();
    let providers = Providers {
        media,
        ..Providers::default()
    };
    AppState {
        service: Arc::new(
            Service::new(providers, Vec::new(), Duration::from_millis(200))
                .with_access(toml::from_str(rules).unwrap()),
        ),
        config,
        auth: auth.clone(),
        ..state(store, "")
    }
}

#[tokio::test]
async fn a_film_ends_with_a_change_that_concerns_it_and_with_no_other() {
    let other = "[[services]]\nid = \"notes\"\nadapter = \"web\"\nurl = \"http://127.0.0.1:1/n\"\n";
    let unrelated = format!("[interface]\ntheme = \"cyberpunk\"\n{FILMS}{other}");
    let elsewhere = format!("{FILMS_RULE}[services.notes]\npeople = {{ ana = \"read\" }}\n");
    let moved = FILMS.replace("/films\"\ntoken", "/moved\"\ntoken");
    let another_secret = FILMS.replace("/run/films", "/run/others");
    let shared = FILMS_RULE.replace("phone = \"read\"", "phone = \"read\", ana = \"read\"");
    let taken = FILMS_RULE.replace("read", "discover");
    let named = format!("{FILMS_RULE}[services.notes]\npeople = {{ phone = \"read\" }}\n");
    let cases = [
        (
            "an unrelated change",
            unrelated.as_str(),
            elsewhere.as_str(),
            true,
            true,
        ),
        ("the source removed", other, FILMS_RULE, true, false),
        ("its address changed", &moved, FILMS_RULE, true, false),
        (
            "its secret changed",
            &another_secret,
            FILMS_RULE,
            true,
            false,
        ),
        ("its rule changed", FILMS, &shared, true, false),
        ("its rule removed", FILMS, "", true, false),
        ("the grant taken away", FILMS, &taken, true, false),
        (
            "another rule that names the person",
            FILMS,
            &named,
            true,
            false,
        ),
        ("the person removed", FILMS, FILMS_RULE, false, false),
    ];
    for (what, file, rules, stays, goes_on) in cases {
        let store = Arc::new(MemoryStore::default());
        let auth = state(&store, "").auth;
        let first = screening(&store, &auth, FILMS, FILMS_RULE);
        let before = Arc::downgrade(&first.service);
        let (server, live) = live_router(first);
        let token = television(&server).await;
        let play = "/api/v1/media/catalog/media/play";
        let film = json!({"library": "1", "item": "2"});
        let ticket = device_post(&server, play, &token, film).await;
        assert_eq!(ticket.status, StatusCode::OK, "{what}: {}", ticket.body);
        let ticket = ticket.json();
        let part = || {
            let (path, cookie) = (&ticket["path"], &ticket["cookie"]);
            let headers = [("cookie", cookie.as_str().unwrap()), ("range", "bytes=3-5")];
            let server = &server;
            async move { call(server, "GET", path.as_str().unwrap(), &headers, "").await }
        };
        assert_eq!(part().await.body, "def", "{what}");

        if !stays {
            auth.set_roster(Default::default());
        }
        live.replace(screening(&store, &auth, file, rules));
        // Nothing holds the service that gave it: the new one serves it.
        assert!(before.upgrade().is_none(), "{what}");
        // And one more change, of the same settings.
        for _ in 0..2 {
            let part = part().await;
            if goes_on {
                assert_eq!(part.status, StatusCode::PARTIAL_CONTENT, "{what}");
                assert_eq!(part.body, "def", "{what}");
            } else {
                assert_eq!(part.status, StatusCode::UNAUTHORIZED, "{what}");
            }
            live.replace(screening(&store, &auth, file, rules));
        }
        // What was over stays over when the settings are put back.
        live.replace(screening(&store, &auth, FILMS, FILMS_RULE));
        if !goes_on {
            assert_eq!(part().await.status, StatusCode::UNAUTHORIZED, "{what}");
        }
    }
}

#[tokio::test]
async fn an_issued_agent_reaches_what_its_issuer_does_where_the_rule_says_agents() {
    for (agents, sees) in [("", false), ("agents = true\n", true)] {
        let store = Arc::new(MemoryStore::default());
        let rules = format!("[services.wiki]\npeople = {{ phone = \"read\" }}\n{agents}");
        let server = router(state(&store, &rules));
        let request = json!({"name": "helper", "kind": "agent", "role": "viewer"});
        let issued = device_post(&server, "/api/v1/credentials", OPERATOR, request).await;
        assert_eq!(issued.status, StatusCode::CREATED, "{}", issued.body);
        let token = issued.json()["token"].as_str().unwrap().to_string();
        let services = get_as(&server, "/api/v1/services", &token).await.unwrap();
        assert_eq!(services.body.contains("\"wiki\""), sees, "{agents}");
        assert!(services.body.contains(MARK), "no rule hides these");
    }
}

/// A request manager that takes everything.
struct Takes;

#[async_trait]
impl paapeos_core::ports::RequestProvider for Takes {
    fn name(&self) -> String {
        "Requests".into()
    }
    fn request_id(&self) -> Option<&str> {
        Some("films")
    }
    async fn requests(&self) -> ProviderResult<paapeos_core::model::Requests> {
        Err(paapeos_core::ports::ProviderError::Unsupported(
            "none".into(),
        ))
    }
    async fn search_titles(
        &self,
        _: &str,
    ) -> ProviderResult<Vec<paapeos_core::media_requests::Match>> {
        Ok(Vec::new())
    }
    async fn request_title(
        &self,
        _: paapeos_core::media_requests::Kind,
        _: u64,
    ) -> ProviderResult<paapeos_core::media_requests::Availability> {
        Ok(paapeos_core::media_requests::Availability::Requested)
    }
}

#[tokio::test]
async fn an_operator_acts_only_as_far_as_the_rule_lets_them() {
    let selection = json!({"id": 5, "kind": "tv", "confirm": true, "all_seasons": true});
    for (grant, status, can_request) in [
        ("operate", StatusCode::OK, true),
        ("read", StatusCode::FORBIDDEN, false),
        ("none", StatusCode::NOT_FOUND, false),
    ] {
        let store = Arc::new(MemoryStore::default());
        let mut state = state(&store, "");
        let providers = Providers {
            requests: vec![Sourced::new("seerr", Arc::new(Takes))],
            ..Providers::default()
        };
        let rules = format!("[services.seerr]\npeople = {{ phone = \"{grant}\" }}\n");
        state.service = Arc::new(
            Service::new(providers, Vec::new(), Duration::from_millis(200))
                .with_audit(store.clone())
                .with_access(toml::from_str(&rules).unwrap()),
        );
        let server = router(state);
        let path = "/api/v1/media/requests/films";
        let answer = device_post(&server, path, OPERATOR, selection.clone()).await;
        assert_eq!(answer.status, status, "{grant}: {}", answer.body);
        let path = "/api/v1/media/requests/search?q=film";
        let found = get_as(&server, path, OPERATOR).await.unwrap();
        assert_eq!(
            found.json()["can_request"],
            can_request,
            "{grant}: {}",
            found.body
        );
    }
}

#[tokio::test]
async fn a_device_watches_on_itself_and_an_operator_on_any_player() {
    let server = cinema(&Arc::new(MemoryStore::default()), "");
    let token = television(&server).await;
    let watch = "/api/v1/media/catalog/media/watch";
    let here =
        json!({"item": "2", "player": "p1", "own": true, "platform": "tizen", "resume": true});
    let there = json!({"item": "2", "player": "p1", "own": false});

    let players = get_as(&server, "/api/v1/media/players", &token)
        .await
        .unwrap();
    assert_eq!(players.status, StatusCode::OK, "{}", players.body);
    let expected = json!({"sources": [{
        "id": "media", "name": "Fixture", "error": null,
        "players": [{"id": "p1", "name": "Living room", "product": "Fixture for TV",
                     "platform": "tizen", "controllable": true}],
        "apps": [{"platform": "tizen", "id": "example.app"}]
    }]});
    assert_eq!(players.json(), expected);

    // The device itself, on the player it remembers.
    let answer = device_post(&server, watch, &token, here.clone()).await;
    assert_eq!(answer.status, StatusCode::ACCEPTED, "{}", answer.body);
    let told = answer.json();
    let player = json!({"id": "p1", "name": "Living room", "product": "Fixture for TV"});
    assert_eq!(told["state"], "waiting");
    assert_eq!(told["player"], player);
    assert_eq!(
        told["app"],
        json!({"platform": "tizen", "id": "example.app"})
    );
    // It plays once the media server shows it there.
    let path = format!("/api/v1/media/watch/{}", told["watch"].as_str().unwrap());
    let mut status = Value::Null;
    for _ in 0..200 {
        status = get_as(&server, &path, &token).await.unwrap().json();
        if status["state"] != "waiting" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(
        status,
        json!({"state": "playing", "player": player, "reason": null, "players": [], "resume": true})
    );
    // Nobody else reads it.
    let other = get_as(&server, &path, OPERATOR).await.unwrap();
    assert_eq!(other.status, StatusCode::NOT_FOUND, "{}", other.body);

    // It remembers none: the server looks for the one that appears.
    let first = json!({"item": "2", "own": true, "platform": "tizen", "resume": true});
    let answer = device_post(&server, watch, &token, first).await;
    assert_eq!(answer.status, StatusCode::ACCEPTED, "{}", answer.body);
    let waiting = answer.json();
    assert_eq!(waiting["state"], "waiting");
    assert_eq!(waiting["player"], Value::Null, "nobody was named");
    assert_eq!(waiting["wait_secs"], 25);
    let path = format!("/api/v1/media/watch/{}", waiting["watch"].as_str().unwrap());
    let status = get_as(&server, &path, &token).await.unwrap();
    assert_eq!(status.json()["state"], "waiting", "{}", status.body);

    // A token without a device session has no device of its own, a viewer
    // does not play on another's, an operator does.
    for (reader, body, expected) in [
        (OPERATOR, here.clone(), StatusCode::FORBIDDEN),
        (token.as_str(), there.clone(), StatusCode::FORBIDDEN),
        (OPERATOR, there, StatusCode::ACCEPTED),
        // The player refuses this title: it is over at once.
        (
            OPERATOR,
            json!({"item": "3", "player": "p1", "own": false}),
            StatusCode::OK,
        ),
        (
            OPERATOR,
            json!({"item": "2", "own": false}),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
    ] {
        let answer = device_post(&server, watch, reader, body.clone()).await;
        assert_eq!(answer.status, expected, "{body}: {}", answer.body);
        if !expected.is_success() {
            assert!(answer.json()["error"].is_string(), "{}", answer.body);
        }
    }
    let nowhere = "/api/v1/media/catalog/nowhere/watch";
    let answer = device_post(&server, nowhere, &token, here.clone()).await;
    assert_eq!(answer.status, StatusCode::NOT_FOUND, "{}", answer.body);
    let anonymous = call(
        &server,
        "POST",
        watch,
        &[("content-type", "application/json")],
        &here.to_string(),
    )
    .await;
    assert_eq!(anonymous.status, StatusCode::UNAUTHORIZED);
}

/// A server with the wiki of [`file`], one media server `films` and one
/// request manager `seerr`, and the rules `rules`.
fn household(store: &Arc<MemoryStore>, rules: &str) -> Router {
    let config = Config::from_toml(&file()).unwrap();
    let (_, mut services) = registry::build(&config.services, &HttpSettings::default()).unwrap();
    services.retain(|service| service.id == "wiki");
    let providers = Providers {
        media: vec![Sourced::new("films", Arc::new(MediaFixture))],
        requests: vec![Sourced::new("seerr", Arc::new(Takes))],
        ..Providers::default()
    };
    let mut state = state(store, "");
    state.service = Arc::new(
        Service::new(
            providers,
            config.declared_apps(),
            Duration::from_millis(200),
        )
        .with_services(services)
        .with_audit(store.clone())
        .with_access(toml::from_str(rules).unwrap()),
    );
    router(state)
}

#[tokio::test]
async fn a_member_and_their_television_have_what_a_rule_grants_them() {
    let play = "/api/v1/media/catalog/media/play";
    let film = json!({"library": "1", "item": "2"});
    let selection = json!({"id": 5, "kind": "tv", "confirm": true, "all_seasons": true});
    for grant in ["", "read", "operate"] {
        let rules = if grant.is_empty() {
            // Rules that name somebody else.
            "[services.films]\npeople = { phone = \"read\" }\n".to_string()
        } else {
            format!(
                "[services.wiki]\npeople = {{ kid = \"open\" }}\n\
                 [services.films]\npeople = {{ kid = \"read\" }}\n\
                 [services.seerr]\npeople = {{ kid = \"{grant}\" }}\n"
            )
        };
        let server = household(&Arc::new(MemoryStore::default()), &rules);
        // The member lets their own television in.
        let code = ask_for_a_code(&server, "kid-tv").await;
        let approve = json!({"code": code["user_code"], "role": "member", "name": "kid-tv"});
        let approved = device_post(&server, "/api/v1/device/approve", MEMBER, approve).await;
        assert_eq!(approved.status, StatusCode::OK, "{}", approved.body);
        let token = poll(&server, code["device_code"].as_str().unwrap())
            .await
            .json()["access_token"]
            .as_str()
            .unwrap()
            .to_string();
        let granted = !grant.is_empty();

        for reader in [MEMBER, token.as_str()] {
            let services = get_as(&server, "/api/v1/services", reader).await.unwrap();
            assert_eq!(services.status, StatusCode::OK, "{}", services.body);
            assert_eq!(services.body.contains("\"wiki\""), granted, "{grant}");
            let apps = get_as(&server, "/api/v1/apps", reader).await.unwrap();
            assert_eq!(apps.body.contains("/wiki"), granted, "{}", apps.body);
            // A link no rule names is not theirs.
            assert!(!apps.body.contains("Shared link"), "{}", apps.body);
            let catalog = get_as(&server, "/api/v1/media/catalog", reader)
                .await
                .unwrap()
                .json();
            let sources = catalog["sources"].as_array().unwrap();
            assert_eq!(sources.len(), usize::from(granted), "{catalog}");
        }

        let items = get_as(&server, "/api/v1/media/catalog/media/1", &token)
            .await
            .unwrap();
        let ticket = device_post(&server, play, &token, film.clone()).await;
        if granted {
            assert_eq!(items.json()["items"][0]["title"], "Film", "{}", items.body);
            assert_eq!(ticket.status, StatusCode::OK, "{}", ticket.body);
            let ticket = ticket.json();
            let cookie = ticket["cookie"].as_str().unwrap();
            let path = ticket["path"].as_str().unwrap();
            let stream = call(&server, "GET", path, &[("cookie", cookie)], "").await;
            assert_eq!(stream.body, "abcdefghij");
        } else {
            assert_eq!(items.status, StatusCode::NOT_FOUND, "{}", items.body);
            assert_eq!(ticket.status, StatusCode::NOT_FOUND, "{}", ticket.body);
        }

        let search = "/api/v1/media/requests/search?q=film";
        let found = get_as(&server, search, &token).await.unwrap().json();
        assert_eq!(found["can_request"], grant == "operate", "{found}");
        let sources = found["sources"].as_array().unwrap();
        assert_eq!(sources.len(), usize::from(granted), "{found}");
        let path = "/api/v1/media/requests/films";
        let asked = device_post(&server, path, &token, selection.clone()).await;
        let expected = if grant == "operate" {
            StatusCode::OK
        } else {
            StatusCode::FORBIDDEN
        };
        assert_eq!(asked.status, expected, "{grant}: {}", asked.body);
    }
}

/// A subtitle manager that has one episode of one series, and finds
/// Portuguese once it is asked for.
#[derive(Default)]
struct Subs {
    asked: std::sync::Mutex<Vec<String>>,
}

#[async_trait]
impl paapeos_core::ports::SubtitleProvider for Subs {
    fn name(&self) -> String {
        "Subtitles".into()
    }
    async fn subtitles(&self) -> ProviderResult<paapeos_core::model::Subtitles> {
        Err(paapeos_core::ports::ProviderError::Unsupported(
            "none".into(),
        ))
    }
    fn subtitle_id(&self) -> Option<&str> {
        Some("subs")
    }
    async fn subtitles_of(
        &self,
        work: &paapeos_core::media_subtitles::Work,
    ) -> ProviderResult<paapeos_core::media_subtitles::Subtitled> {
        use paapeos_core::media_subtitles::{Language, Subtitled};
        if (work.tvdb, work.season, work.episode) != (Some(12345), Some(2), Some(3)) {
            return Ok(Subtitled::default());
        }
        let language = |code: &str, name: &str| Language {
            code: code.into(),
            name: name.into(),
            forced: false,
            hi: false,
        };
        let (english, portuguese) = (language("en", "English"), language("pt", "Portuguese"));
        let (has, missing) = if self.asked.lock().unwrap().is_empty() {
            (vec![english], vec![portuguese])
        } else {
            (vec![english, portuguese], vec![])
        };
        Ok(Subtitled {
            known: true,
            has,
            missing,
        })
    }
    async fn ask_subtitle(
        &self,
        _: &paapeos_core::media_subtitles::Work,
        language: &str,
    ) -> ProviderResult<paapeos_core::media_subtitles::Asked> {
        self.asked.lock().unwrap().push(language.into());
        Ok(paapeos_core::media_subtitles::Asked::Found)
    }
}

#[tokio::test]
async fn a_subtitle_is_asked_for_as_far_as_the_rule_lets_and_its_end_is_read() {
    let selection = json!({
        "kind": "episode", "tvdb": 12345, "season": 2, "episode": 3,
        "language": "pt", "confirm": true,
    });
    let episode = "/api/v1/media/subtitles?kind=episode&tvdb=12345&season=2&episode=3";
    let path = "/api/v1/media/subtitles/subs";
    for (grant, status) in [
        ("operate", StatusCode::ACCEPTED),
        ("read", StatusCode::FORBIDDEN),
        ("none", StatusCode::NOT_FOUND),
    ] {
        let store = Arc::new(MemoryStore::default());
        let subs = Arc::new(Subs::default());
        let mut state = state(&store, "");
        let providers = Providers {
            subtitles: vec![Sourced::new("subs", subs.clone())],
            ..Providers::default()
        };
        let rules = format!("[services.subs]\npeople = {{ phone = \"{grant}\" }}\n");
        state.service = Arc::new(
            Service::new(providers, Vec::new(), Duration::from_millis(200))
                .with_audit(store.clone())
                .with_access(toml::from_str(&rules).unwrap()),
        );
        let server = router(state);
        let list = get_as(&server, episode, OPERATOR).await.unwrap();
        assert_eq!(list.status, StatusCode::OK, "{}", list.body);
        let expected = json!({"sources": [{
            "id": "subs", "name": "Subtitles", "known": true,
            "has": [{"code": "en", "name": "English", "forced": false, "hi": false}],
            "missing": [{"code": "pt", "name": "Portuguese", "forced": false, "hi": false}],
            "asks": [], "can_ask": grant == "operate", "error": null,
        }]});
        if grant == "none" {
            assert_eq!(list.json(), json!({ "sources": [] }));
        } else {
            assert_eq!(list.json(), expected);
        }
        let answer = device_post(&server, path, OPERATOR, selection.clone()).await;
        assert_eq!(answer.status, status, "{grant}: {}", answer.body);
        if grant != "operate" {
            assert!(subs.asked.lock().unwrap().is_empty());
            continue;
        }
        assert_eq!(answer.json(), json!({"state": "searching"}));
        let mut asks = serde_json::Value::Null;
        for _ in 0..500 {
            let list = get_as(&server, episode, OPERATOR).await.unwrap();
            asks = list.json()["sources"][0]["asks"].clone();
            if asks[0]["state"] != "searching" {
                assert_eq!(list.json()["sources"][0]["has"][1]["code"], "pt");
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(asks, json!([{"code": "pt", "state": "found"}]));
        assert_eq!(*subs.asked.lock().unwrap(), ["pt"]);

        let unknown = "/api/v1/media/subtitles?kind=film&tmdb=603";
        let unknown = get_as(&server, unknown, OPERATOR).await.unwrap();
        assert_eq!(unknown.json()["sources"][0]["known"], false);
        for wrong in [
            "",
            "?kind=film",
            "?kind=episode&tvdb=1",
            "?kind=film&tmdb=x",
        ] {
            let wrong = format!("/api/v1/media/subtitles{wrong}");
            let answer = get_as(&server, &wrong, OPERATOR).await.unwrap();
            assert_eq!(answer.status, StatusCode::BAD_REQUEST, "{wrong}");
        }
        for (field, value) in [("confirm", json!(false)), ("kind", json!("song"))] {
            let mut wrong = selection.clone();
            wrong[field] = value;
            let answer = device_post(&server, path, OPERATOR, wrong).await;
            assert_eq!(answer.status, StatusCode::BAD_REQUEST, "{}", answer.body);
        }
        let other = "/api/v1/media/subtitles/other";
        let answer = device_post(&server, other, OPERATOR, selection.clone()).await;
        assert_eq!(answer.status, StatusCode::NOT_FOUND, "{}", answer.body);
    }
}

#[path = "access_host_tests.rs"]
mod access_host_tests;
