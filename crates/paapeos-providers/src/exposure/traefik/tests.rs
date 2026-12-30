use super::*;
use axum::extract::{RawQuery, State};
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use paapeos_core::exposure::reach::SignInBy;
use paapeos_core::exposure::House;
use paapeos_core::forward_auth::AskedAt;
use serde_json::json;
use std::sync::{Arc, Mutex};

/// What a real Traefik 3.8 answered with the owner's file of
/// `.github/live/reach/traefik.sh`.
fn recorded() -> Api {
    let read = |text: &str| serde_json::from_str::<Vec<Value>>(text).unwrap();
    Api {
        routers: read(include_str!("../../../tests/fixtures/traefik/routers.json")),
        services: read(include_str!(
            "../../../tests/fixtures/traefik/services.json"
        )),
        middlewares: read(include_str!(
            "../../../tests/fixtures/traefik/middlewares.json"
        )),
        entry_points: read(include_str!(
            "../../../tests/fixtures/traefik/entrypoints.json"
        )),
    }
}

fn front() -> Front {
    Front {
        addresses: vec!["192.0.2.30".into()],
        sees_clients: Some(true),
    }
}

fn routes(api: &Api) -> Vec<Route> {
    api.routes(&front(), "192.0.2.30".parse().ok())
}

fn net(text: &str) -> Network {
    Network::parse(text).unwrap()
}

/// The routes of `host`, as the use case gives them to the enforcer.
fn target(api: &Api, service: &str, host: &str, reach: Reach) -> Target {
    let mut routes = routes(api);
    routes.retain(|route| route.hosts.iter().any(|h| h == host));
    Target {
        service: service.into(),
        url: Some(format!("http://{host}")),
        reach,
        house: House {
            domains: Vec::new(),
            networks: vec![net("192.0.2.0/24")],
        },
        vpn: vec![net("100.64.0.0/10")],
        routes,
        namespaces: Vec::new(),
    }
}

const WIKI: &str = "wiki.home.example.org";
const PHOTOS: &str = "photos.home.example.org";

/// The copy of the wiki's router paapeOS writes.
const WIKI_FILE: &str = r#"# Written by paapeOS: who may reach wiki. It replaces and removes this file by itself.

[http.middlewares.paapeos-reach-wiki.ipAllowList]
sourceRange = ["192.0.2.0/24"]

[http.routers.paapeos-reach-wiki]
entryPoints = ["web"]
middlewares = ["paapeos-reach-wiki"]
priority = 30
rule = "Host(`wiki.home.example.org`)"
service = "wiki@file"

[http.routers.paapeos-reach-wiki.observability]
accessLogs = true
metrics = true
traceVerbosity = "minimal"
tracing = true
"#;

/// `api` once Traefik loaded `file`, as it lists what is in one.
fn with_file(api: &Api, file: &str) -> Api {
    let table: toml::Table = toml::from_str(file).unwrap();
    let http = serde_json::to_value(&table["http"]).unwrap();
    let add = |list: &[Value], kind: &str| {
        let mut list = list.to_vec();
        for (name, item) in http[kind].as_object().unwrap() {
            let mut item = item.clone();
            item["name"] = json!(format!("{name}@file"));
            item["provider"] = json!("file");
            item["status"] = json!("enabled");
            if let Some(own) = item.get_mut("middlewares").and_then(Value::as_array_mut) {
                for name in own {
                    *name = json!(qualified(name.as_str().unwrap(), "file"));
                }
            }
            list.push(item);
        }
        list
    };
    Api {
        routers: add(&api.routers, "routers"),
        middlewares: add(&api.middlewares, "middlewares"),
        services: api.services.clone(),
        entry_points: api.entry_points.clone(),
    }
}

#[test]
fn routers_become_routes_with_what_is_in_front_of_them() {
    let routes = routes(&recorded());
    let names: Vec<&str> = routes.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "admin@file",
            "diary@file",
            "half@file",
            "paths@file",
            "photos@file",
            "tasks@file",
            "websecure-photos@file",
            "wiki@file"
        ],
        "neither a disabled router nor Traefik's own"
    );
    let named = |name: &str| routes.iter().find(|r| r.name == name).unwrap();
    let wiki = named("wiki@file");
    assert_eq!(wiki.hosts, [WIKI]);
    assert_eq!(wiki.backends, ["192.0.2.21:80"]);
    assert_eq!(wiki.addresses, ["192.0.2.30"]);
    assert_eq!(
        (wiki.sign_in, wiki.client_address),
        (Some(false), Some(true))
    );
    assert!(wiki.allow_list.is_empty());
    // Two hosts, and a sign-in inside a chain.
    let photos = named("websecure-photos@file");
    assert_eq!(photos.hosts, [PHOTOS, "pictures.home.example.org"]);
    assert_eq!(photos.backends, ["192.0.2.22:80"]);
    assert_eq!(photos.sign_in, Some(true));
    assert_eq!(named("admin@file").sign_in, Some(true));
    // A service made of two; `localhost` is the proxy's machine.
    assert_eq!(
        named("half@file").backends,
        ["192.0.2.23:3000", "192.0.2.30:3000"]
    );
}

/// The address the lines of the settings page had Traefik ask.
const ASKED: &str = "http://paapeos.internal:18090/forward-auth";

#[test]
fn a_route_says_which_forward_authentication_it_asks() {
    let own = AskedAt::new(&[ASKED.into()], None);
    let read = routes(&recorded());
    let named = |name: &str| read.iter().find(|r| r.name == name).unwrap();
    // Through the chain of the two middlewares of the lines.
    let diary = named("diary@file");
    assert_eq!(diary.asks, [vec![ASKED.to_string()]]);
    assert_eq!(own.judge(diary), Some(SignInBy::ThisServer));
    assert_eq!(diary.tls, Some(false));
    // Another server, and a password of Traefik's own.
    assert_eq!(own.judge(named("tasks@file")), Some(SignInBy::Other));
    assert_eq!(own.judge(named("admin@file")), Some(SignInBy::Other));
    assert_eq!(own.judge(named("wiki@file")), None);
    assert_eq!(named("websecure-photos@file").tls, Some(true));
    // A rule of paths alone may take what is meant for any host of its
    // entry point that does not come before it.
    let paths = named("paths@file");
    assert!(paths.hosts.is_empty());
    for host in ["diary.home.example.org", WIKI] {
        assert!(paths.may_take.iter().any(|h| h == host), "{paths:?}");
    }
    assert!(named("wiki@file").may_take.is_empty());
}

/// With `trustForwardHeader` whoever asks says which application and which
/// path the question is about, so what is asked proves nothing.
#[test]
fn what_is_asked_with_the_browsers_own_headers_does_not_count() {
    let mut api = recorded();
    let auth = api
        .middlewares
        .iter_mut()
        .find(|m| m["name"] == "paapeos-asks@file")
        .unwrap();
    auth["forwardAuth"]["trustForwardHeader"] = json!(true);
    let read = routes(&api);
    let diary = read.iter().find(|r| r.name == "diary@file").unwrap();
    assert_eq!(diary.sign_in, Some(true));
    assert!(diary.asks.is_empty());
    let own = AskedAt::new(&[ASKED.into()], None);
    assert_eq!(own.judge(diary), Some(SignInBy::Other));
}

/// The host alone leads to the program only when the rule takes every page.
#[test]
fn a_rule_that_takes_some_pages_is_no_front_door() {
    for (rule, some) in [
        ("Host(`a.example.org`)", false),
        ("Host(`a.example.org`) && PathPrefix(`/`)", false),
        ("Host(`a.example.org`) && !PathPrefix(`/x`)", false),
        ("Host(`a.example.org`) && ClientIP(`192.0.2.0/24`)", false),
        ("Host(`a.example.org`) || PathPrefix(`/x`)", false),
        ("Host(`a.example.org`) && PathPrefix(`/x`)", true),
        (
            "(Host(`a.example.org`) && (Path(`/x`) || PathPrefix(`/y`)))",
            true,
        ),
        (
            "Host(`a.example.org`) && (Path(`/x`) || PathPrefix(`/`))",
            false,
        ),
        ("Host(`a.example.org`) && HeadersRegexp(`X`, `y`)", true),
        (
            "Host(`a.example.org`) || (Host(`b.example.org`) && Path(`/x`))",
            true,
        ),
    ] {
        assert_eq!(takes_some(rule), some, "{rule}");
    }
}

/// A rule that names its host in one alternative and not in another may take
/// what is meant for any host.
#[test]
fn a_rule_is_held_to_its_hosts_only_when_every_alternative_names_one() {
    for (rule, takes) in [
        ("Host(`a.example.org`)", false),
        ("Host(`a.example.org`) || Host(`b.example.org`)", false),
        (
            "Host(`a.example.org`) && (PathPrefix(`/x`) || PathPrefix(`/y`))",
            false,
        ),
        ("(Host(`a.example.org`) && !PathPrefix(`/x`))", false),
        ("Host(`a.example.org`) && PathRegexp(`^/(a||b)$`)", false),
        ("Host(`a.example.org`) || PathPrefix(`/x`)", true),
        ("(PathPrefix(`/x`)) || (Host(`a.example.org`))", true),
        ("(Host(`a.example.org`) || PathPrefix(`/x`))", true),
        (
            "Host(`a.example.org`) || HostRegexp(`^.+\\.example\\.org$`)",
            true,
        ),
        ("HostRegexp(`^.+$`) && PathPrefix(`/x`)", true),
        ("!Host(`a.example.org`)", true),
        ("!(Host(`a.example.org`) || Host(`b.example.org`))", true),
        ("PathPrefix(`/x`)", true),
        ("", true),
    ] {
        assert_eq!(takes_unnamed(rule), takes, "{rule}");
    }
}

#[test]
fn a_rule_names_the_hosts_it_answers_for() {
    assert_eq!(
        hosts("Host(`a.example.org`, \"B.example.org\")"),
        ["a.example.org", "b.example.org"]
    );
    assert_eq!(
        hosts("(host( `a.example.org` ) && PathPrefix(`/x`)) || HOST(`c.example.org`)"),
        ["a.example.org", "c.example.org"]
    );
    for none in [
        "HostRegexp(`^.+$`)",
        "!Host(`a`)",
        "PathPrefix(`/`)",
        "Host(`a",
        "Host(",
        "",
    ] {
        assert!(hosts(none).is_empty(), "{none}");
    }
}

#[test]
fn addresses_are_the_owners_or_the_apis() {
    assert_eq!(front_address("192.0.2.30").unwrap(), "192.0.2.30");
    assert_eq!(front_address("192.0.2.30:443").unwrap(), "192.0.2.30:443");
    assert_eq!(front_address("2001:db8::1").unwrap(), "[2001:db8::1]");
    assert_eq!(
        front_address("[2001:db8::1]:443").unwrap(),
        "[2001:db8::1]:443"
    );
    assert!(front_address("proxy.example.org").is_err());
    let known = |url: &str| {
        Traefik::new(Client::new(), url, Login::default(), Front::default())
            .front
            .addresses
    };
    assert_eq!(known("http://192.0.2.30:8080"), ["192.0.2.30"]);
    assert_eq!(known("http://[2001:db8::1]:8080"), ["[2001:db8::1]"]);
    // Neither says where the proxy answers, so it is not known.
    assert!(known("http://proxy.example.org").is_empty());
    assert!(known("http://127.0.0.1:8080").is_empty());
}

#[test]
fn an_allow_list_is_read_only_when_it_holds() {
    let with = |lists: Value| {
        let mut api = recorded();
        let mut wanted = Vec::new();
        for (at, list) in lists.as_array().unwrap().iter().enumerate() {
            let name = format!("list{at}@file");
            api.middlewares
                .push(json!({ "name": name, "provider": "file", "ipAllowList": list }));
            wanted.push(name);
        }
        let wiki = api.routers.iter_mut().find(|r| r["name"] == "wiki@file");
        wiki.unwrap()["middlewares"] = json!(wanted);
        let route = routes(&api).into_iter().find(|r| r.name == "wiki@file");
        route.unwrap().allow_list
    };
    assert_eq!(
        with(json!([{ "sourceRange": ["192.0.2.0/24", "198.51.100.7"] }])),
        [net("192.0.2.0/24"), net("198.51.100.7")]
    );
    // Both have to let a client in.
    assert_eq!(
        with(json!([{ "sourceRange": ["0.0.0.0/0"] }, { "sourceRange": ["192.0.2.0/24"] }])),
        [net("192.0.2.0/24")]
    );
    // One that judges a header, and one that cannot be read whole.
    assert!(
        with(json!([{ "sourceRange": ["192.0.2.0/24"], "ipStrategy": { "depth": 1 } }])).is_empty()
    );
    assert!(with(json!([{ "sourceRange": ["192.0.2.0/24", "house"] }])).is_empty());
}

#[test]
fn the_file_is_a_copy_of_the_router_with_the_house_in_front() {
    let api = recorded();
    let wiki = target(&api, "wiki", WIKI, Reach::House);
    let originals = api.originals(&wiki).unwrap();
    assert_eq!(api.refusal("wiki", &originals), None);
    let file = api.file("wiki", &originals, &wiki.allowed()).unwrap();
    assert_eq!(file, WIKI_FILE);

    // On two entry points, with a chain and a priority of its own. What an
    // entry point adds by itself is not written twice.
    let photos = target(&api, "photos", PHOTOS, Reach::Vpn);
    let originals = api.originals(&photos).unwrap();
    assert_eq!(originals.len(), 2);
    assert_eq!(api.refusal("photos", &originals), None);
    let file = api.file("photos", &originals, &photos.allowed()).unwrap();
    let file: toml::Table = toml::from_str(&file).unwrap();
    let routers = file["http"]["routers"].as_table().unwrap();
    let names: Vec<&String> = routers.keys().collect();
    assert_eq!(
        names,
        ["paapeos-reach-photos_web", "paapeos-reach-photos_websecure"]
    );
    let secure = &routers["paapeos-reach-photos_websecure"];
    assert_eq!(secure["priority"].as_integer(), Some(501));
    assert_eq!(secure["tls"]["options"].as_str(), Some("default"));
    let middlewares: Vec<&str> = secure["middlewares"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(toml::Value::as_str)
        .collect();
    assert_eq!(middlewares, ["paapeos-reach-photos", "guarded@file"]);
    let list = &file["http"]["middlewares"]["paapeos-reach-photos"]["ipAllowList"];
    assert_eq!(list["sourceRange"].as_array().unwrap().len(), 2);
}

#[test]
fn a_name_without_a_provider_is_of_the_routers_own() {
    let mut api = recorded();
    for list in [&mut api.routers, &mut api.services] {
        for item in list.iter_mut().filter(|i| i["name"] == "wiki@file") {
            item["name"] = json!("wiki@docker");
            item["provider"] = json!("docker");
        }
    }
    let router = api.routers.iter_mut().find(|r| r["name"] == "wiki@docker");
    let router = router.unwrap();
    router["middlewares"] = json!(["strip"]);
    router["tls"] = json!({ "options": "modern", "certResolver": "house" });
    let wiki = target(&api, "wiki", WIKI, Reach::House);
    let originals = api.originals(&wiki).unwrap();
    let file = api.file("wiki", &originals, &wiki.allowed()).unwrap();
    for line in [
        "service = \"wiki@docker\"",
        "middlewares = [\"paapeos-reach-wiki\", \"strip@docker\"]",
        "options = \"modern@docker\"",
        "certResolver = \"house\"",
    ] {
        assert!(file.contains(line), "{line} in {file}");
    }
}

#[test]
fn a_router_shadowed_by_the_copy_is_one_route_not_two() {
    let api = with_file(&recorded(), WIKI_FILE);
    let wiki = target(&api, "wiki", WIKI, Reach::House);
    let names: Vec<&str> = wiki.routes.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["paapeos-reach-wiki@file"]);
    assert_eq!(wiki.routes[0].allow_list, [net("192.0.2.0/24")]);
    assert_eq!(wiki.routes[0].backends, ["192.0.2.21:80"]);
    // Asked again, the same file: the copy is made of the owner's router.
    let originals = api.originals(&wiki).unwrap();
    assert_eq!(name_of(originals[0]), "wiki@file");
    assert_eq!(api.refusal("wiki", &originals), None);
    assert_eq!(
        api.file("wiki", &originals, &wiki.allowed()).unwrap(),
        WIKI_FILE
    );

    // Whatever the copy does not stand in front of is a route again.
    let changed = |key: &str, value: Value| {
        let mut api = with_file(&recorded(), WIKI_FILE);
        let router = api.routers.iter_mut().find(|r| r["name"] == "wiki@file");
        router.unwrap()[key] = value;
        let target = target(&api, "wiki", WIKI, Reach::House);
        let originals = api.originals(&target).unwrap();
        assert_eq!(api.refusal("wiki", &originals), None, "{key}");
        assert!(originals.iter().all(|r| !ours(r)), "{key}");
        target.routes.len()
    };
    assert_eq!(changed("priority", json!(900)), 2);
    assert_eq!(changed("entryPoints", json!(["web", "websecure"])), 2);
    assert_eq!(changed("tls", json!({ "certResolver": "house" })), 2);
    assert_eq!(
        changed(
            "rule",
            json!("Host(`wiki.home.example.org`) && Method(`GET`)")
        ),
        2
    );
}

#[test]
fn what_a_copy_cannot_stand_for_is_refused() {
    let refused = |api: &Api, service: &str, host: &str| {
        let target = target(api, service, host, Reach::House);
        match api.originals(&target) {
            Ok(originals) => api.refusal(service, &originals),
            Err(refusal) => Some(refusal),
        }
    };
    let shared = |object: &str| {
        Some(Refusal::Shared {
            object: object.into(),
        })
    };
    let api = recorded();
    assert_eq!(
        refused(&api, "proxy", "proxy.home.example.org"),
        Some(Refusal::ProxyNotSupported {
            route: "admin@file".into()
        }),
        "Traefik's own API"
    );
    assert_eq!(
        refused(&api, "half", "half.home.example.org"),
        shared("Service half@file")
    );

    let more = |router: Value| {
        let mut api = recorded();
        let mut router = router;
        router["name"] = json!("more@file");
        router["provider"] = json!("file");
        router["status"] = json!("enabled");
        router["entryPoints"] = json!(["web"]);
        api.routers.push(router);
        api
    };
    // The same host, another service; and another host, the same service.
    let paths = more(json!({ "service": "photos",
        "rule": "Host(`wiki.home.example.org`) && PathPrefix(`/photos`)" }));
    assert_eq!(refused(&paths, "wiki", WIKI), shared("Router more@file"));
    let hosts = more(json!({ "service": "wiki", "rule": "Host(`other.home.example.org`)" }));
    assert_eq!(refused(&hosts, "wiki", WIKI), shared("Service wiki@file"));
    // Two on one entry point with one rule: nobody knows which answers.
    let twice = more(json!({ "service": "wiki", "rule": "Host(`wiki.home.example.org`)" }));
    assert_eq!(refused(&twice, "wiki", WIKI), shared("Router more@file"));
    let child = more(
        json!({ "service": "wiki", "rule": "Host(`x.home.example.org`)",
        "parentRefs": ["wiki@file"] }),
    );
    assert_eq!(
        refused(&child, "x", "x.home.example.org"),
        Some(Refusal::ProxyNotSupported {
            route: "more@file".into()
        })
    );
    // paapeOS's own copy, made for another service at the same address.
    let copied = with_file(&recorded(), WIKI_FILE);
    assert_eq!(
        refused(&copied, "wiki-web", WIKI),
        shared("Router paapeos-reach-wiki@file")
    );
}

/// A Traefik whose file provider watches a directory: it takes a while to
/// load a file, as the real one does.
#[derive(Clone)]
struct Fake {
    dir: PathBuf,
    /// The file it last saw, and since when.
    seen: Arc<Mutex<(Option<String>, Instant)>>,
    /// The file it serves.
    served: Arc<Mutex<Option<String>>>,
    /// Whether it refuses paapeOS's routers.
    refuses: bool,
}

async fn answer(
    State(fake): State<Fake>,
    uri: Uri,
    RawQuery(query): RawQuery,
    headers: HeaderMap,
) -> Response {
    if headers.get("authorization").and_then(|v| v.to_str().ok()) != Some("Basic YW5hOnMzY3JldA==")
    {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let file = std::fs::read_to_string(fake.dir.join("paapeos-reach-wiki.toml")).ok();
    let mut api = recorded();
    {
        let mut seen = fake.seen.lock().unwrap();
        if seen.0 != file {
            *seen = (file, Instant::now());
        }
        let mut served = fake.served.lock().unwrap();
        if seen.1.elapsed() > Duration::from_millis(300) {
            served.clone_from(&seen.0);
        }
        if let Some(file) = served.as_deref() {
            api = with_file(&api, file);
        }
    }
    if fake.refuses {
        for router in api.routers.iter_mut().filter(|r| ours(r)) {
            router["status"] = json!("disabled");
            router["error"] = json!(["no such thing"]);
        }
    }
    let list = match uri.path() {
        "/api/http/routers" => api.routers,
        "/api/http/services" => api.services,
        "/api/http/middlewares" => api.middlewares,
        "/api/entrypoints" => api.entry_points,
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    // Three a page, whatever was asked for.
    let query = query.unwrap_or_default();
    let page = query
        .split('&')
        .find_map(|pair| pair.strip_prefix("page=")?.parse::<usize>().ok())
        .unwrap_or(1);
    let last = page * 3 >= list.len();
    let next = if last { 1 } else { page + 1 };
    let some: Vec<Value> = list.into_iter().skip((page - 1) * 3).take(3).collect();
    ([("X-Next-Page", next.to_string())], axum::Json(some)).into_response()
}

async fn proxy(
    files: &tempfile::TempDir,
    name: &str,
    refuses: bool,
    patience: Duration,
) -> (Traefik, PathBuf) {
    let dir = files
        .path()
        .join(format!("paapeos-traefik-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("password"), "s3cret\n").unwrap();
    let fake = Fake {
        dir: dir.clone(),
        seen: Arc::new(Mutex::new((None, Instant::now()))),
        served: Arc::default(),
        refuses,
    };
    let app = axum::Router::new().fallback(answer).with_state(fake);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    let login = Login {
        username: Some("ana".into()),
        token_file: Some(dir.join("password")),
    };
    let proxy = Traefik::new(Client::new(), &url, login, front()).applying(dir.clone(), patience);
    (proxy, dir)
}

async fn plan(proxy: &Traefik, reach: Reach) -> Plan {
    let routes = proxy.published().await.unwrap().routes;
    let mut target = target(&recorded(), "wiki", WIKI, reach);
    target.routes = routes;
    target
        .routes
        .retain(|route| route.hosts.iter().any(|h| h == WIKI));
    proxy.plan(&target).await.unwrap()
}

#[tokio::test]
async fn a_reach_is_applied_widened_and_undone_through_one_file() {
    let files = tempfile::TempDir::with_prefix("paapeos-traefik-").unwrap();
    let (proxy, dir) = proxy(&files, "apply", false, Duration::from_secs(20)).await;
    let path = dir.join("paapeos-reach-wiki.toml");
    let first = plan(&proxy, Reach::House).await;
    assert_eq!(first.refusal, None);
    assert_eq!(first.cut_off, ["addresses outside 192.0.2.0/24"]);
    assert_eq!(
        first.changes,
        [Change {
            object: "File paapeos-reach-wiki.toml".into(),
            before: None,
            after: Some(WIKI_FILE.into()),
        }]
    );
    assert!(!path.exists(), "shown, not written");

    // Once it is done, Traefik lists it.
    proxy.apply(&first).await.unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), WIKI_FILE);
    assert!(!path.with_extension("tmp").exists());
    let routes = proxy.published().await.unwrap().routes;
    let copy = routes.iter().find(|r| r.name == "paapeos-reach-wiki@file");
    assert_eq!(copy.unwrap().allow_list, [net("192.0.2.0/24")]);
    assert!(routes.iter().all(|r| r.name != "wiki@file"));
    assert!(plan(&proxy, Reach::House).await.changes.is_empty());

    // Wider, then as it was before that, then open, then as it was before.
    let wider = plan(&proxy, Reach::Vpn).await;
    assert_eq!(wider.changes[0].before.as_deref(), Some(WIKI_FILE));
    proxy.apply(&wider).await.unwrap();
    assert!(std::fs::read_to_string(&path)
        .unwrap()
        .contains("100.64.0.0/10"));
    proxy.undo(&wider).await.unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), WIKI_FILE);
    let open = plan(&proxy, Reach::Internet).await;
    assert_eq!(open.changes[0].after, None);
    proxy.apply(&open).await.unwrap();
    assert!(!path.exists());
    proxy.undo(&open).await.unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), WIKI_FILE);
    proxy.undo(&first).await.unwrap();
    assert!(!path.exists());
    proxy.undo(&first).await.unwrap();
}

#[tokio::test]
async fn a_file_paapeos_did_not_write_is_never_touched() {
    let files = tempfile::TempDir::with_prefix("paapeos-traefik-").unwrap();
    let (proxy, dir) = proxy(&files, "owner", false, Duration::from_secs(20)).await;
    let path = dir.join("paapeos-reach-wiki.toml");
    let written = plan(&proxy, Reach::House).await;
    std::fs::write(&path, "# mine\n").unwrap();
    assert_eq!(
        plan(&proxy, Reach::House).await.refusal,
        Some(Refusal::NotOurs {
            object: "File paapeos-reach-wiki.toml".into()
        })
    );
    // Written since the plan was shown.
    assert!(proxy.apply(&written).await.is_err());
    assert!(proxy.undo(&written).await.is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "# mine\n");
    // A plan names no other file.
    for object in [
        "File owner.toml",
        "File paapeos-reach-../x.toml",
        "Router wiki@file",
    ] {
        let mut other = written.clone();
        other.changes[0].object = object.into();
        assert!(proxy.apply(&other).await.is_err(), "{object}");
    }
}

#[tokio::test]
async fn a_file_traefik_does_not_take_is_an_error() {
    let files = tempfile::TempDir::with_prefix("paapeos-traefik-").unwrap();
    let (refusing, _) = proxy(&files, "refuses", true, Duration::from_secs(20)).await;
    let change = plan(&refusing, Reach::House).await;
    let error = refusing.apply(&change).await.unwrap_err().to_string();
    assert!(error.contains("no such thing"), "{error}");

    // It watches another directory.
    let (blind, _) = proxy(&files, "blind", false, Duration::ZERO).await;
    let change = plan(&blind, Reach::House).await;
    let error = blind.apply(&change).await.unwrap_err();
    assert!(matches!(error, ProviderError::Timeout(_)), "{error}");
    assert!(error.to_string().contains("dynamic_dir"), "{error}");
}

#[tokio::test]
async fn an_allow_list_needs_the_house_and_the_clients_address() {
    let files = tempfile::TempDir::with_prefix("paapeos-traefik-").unwrap();
    let (proxy, _) = proxy(&files, "trap", false, Duration::from_secs(20)).await;
    let base = target(&recorded(), "wiki", WIKI, Reach::House);
    let refused = |change: fn(&mut Target)| {
        let mut target = base.clone();
        change(&mut target);
        let proxy = &proxy;
        async move { proxy.plan(&target).await.unwrap().refusal.unwrap().slug() }
    };
    for (change, slug) in [
        (
            (|t| t.routes[0].client_address = None) as fn(&mut Target),
            "client_address_not_known",
        ),
        (
            |t| t.routes[0].client_address = Some(false),
            "client_address_not_preserved",
        ),
        (|t| t.house.networks.clear(), "no_house_networks"),
        (
            |t| {
                t.reach = Reach::Vpn;
                t.vpn.clear();
            },
            "no_vpn_networks",
        ),
        (|t| t.routes.clear(), "routes_not_known"),
        (|t| t.routes[0].name = "gone@file".into(), "not_found"),
    ] {
        assert_eq!(refused(change).await, slug);
    }
}
