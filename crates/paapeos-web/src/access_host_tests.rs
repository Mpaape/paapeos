//! The host of an application that somebody only knows is there (ADR 49, ADR
//! 85) is in no answer: every route of the catalog and every MCP tool, walked
//! as them. A child of `access_view_tests`, whose walk it uses.

use super::*;
use paapeos_core::exposure::reach::{Published, PublishedRoutes, Route};
use paapeos_core::model::{App, AppSource, ClusterNode, Health, Workload};
use paapeos_core::network::Source;
use paapeos_core::ports::ClusterProvider;

/// In the hosts and the skipped paths of the applications, and in the own
/// address of one: never in a name.
const KEPT: &str = "kept-5k";

/// Two applications behind the proxy, a link and a service, neither with a
/// name of its own there. Another link leads to the host of the service.
const FILE: &str = r#"
    [[apps]]
    name = "Diary"
    url = "http://127.0.0.1:1/kept-5k"

    [[apps]]
    name = "Notes page"
    url = "https://notes-kept-5k.example.org/start"

    [[services]]
    id = "notes"
    adapter = "web"
    url = "http://127.0.0.1:2/kept-5k"

    [forward_auth.apps.diary]
    host = "diary-kept-5k.example.org"
    link = "diary"
    skip = ["/kept-5k/"]

    [forward_auth.apps.notes]
    host = "notes-kept-5k.example.org"
    service = "notes"
    skip = ["/kept-5k/"]
"#;

/// Both to the operator; the reader is told that they are there.
const RULES: &str = r#"
    [links.diary]
    people = { phone = "open", tv = "discover" }

    [services.notes]
    people = { phone = "operate", tv = "discover" }
"#;

/// A proxy and a cluster that publish both hosts, and one everybody opens.
struct Edge;

#[async_trait]
impl PublishedRoutes for Edge {
    async fn published(&self) -> ProviderResult<Published> {
        let routes = ["diary", "notes"].map(|name| {
            let host = format!("{name}-{KEPT}.example.org");
            serde_json::from_value::<Route>(json!({
                "source": "", "kind": "proxy", "name": name, "hosts": [host],
                "sign_in": false, "tls": true,
            }))
            .unwrap()
        });
        Ok(Published {
            routes: routes.to_vec(),
            ..Published::default()
        })
    }
}

#[async_trait]
impl ClusterProvider for Edge {
    async fn nodes(&self) -> ProviderResult<Vec<ClusterNode>> {
        Ok(Vec::new())
    }
    async fn workloads(&self) -> ProviderResult<Vec<Workload>> {
        Ok(Vec::new())
    }
    async fn exposed_apps(&self) -> ProviderResult<Vec<App>> {
        let hosts = ["diary-kept-5k", "notes-kept-5k", "weather"];
        let apps = hosts.map(|name| App {
            name: format!("{name}.example.org"),
            url: format!("https://{name}.example.org"),
            category: "apps".into(),
            source: AppSource::Discovered,
            health: Health::Unknown,
            place: None,
            sign_in: None,
            found: Default::default(),
        });
        Ok(apps.to_vec())
    }
}

fn server() -> Router {
    let mut state = state(&Arc::new(MemoryStore::default()), "");
    let config = Config::from_toml(FILE).unwrap();
    let (mut providers, services) =
        registry::build(&config.services, &HttpSettings::default()).unwrap();
    let edge = Arc::new(Edge);
    providers
        .routes
        .push(Source::new("proxy", "Proxy", edge.clone()));
    providers.cluster.push(Sourced::new("cluster", edge));
    let forward_auth = config.forward_auth.as_ref().unwrap();
    let service = Service::new(
        providers,
        config.declared_apps(),
        Duration::from_millis(200),
    )
    .with_services(services)
    .with_access(toml::from_str(RULES).unwrap())
    .with_sign_in(forward_auth, Some("https://paapeos.example.org"), vec![]);
    state.service = Arc::new(service);
    state.config = config;
    router(state)
}

#[tokio::test]
async fn no_route_tells_the_host_of_an_application_that_is_only_known() {
    let server = server();
    // The walk only knows the settings' parts by a wrong name.
    let pages = || {
        let all = reads().into_iter().map(|path| filled(path, "1"));
        all.chain(["/settings/sign_in".to_string()])
    };
    let walk = |token: &'static str| {
        let server = &server;
        let answers = pages().map(move |path| async move {
            let answer = get_as(server, &path, token).await;
            let answer = answer.unwrap_or_else(|| panic!("{path} did not end"));
            (path, answer.body.to_lowercase().contains(KEPT))
        });
        async move {
            let told = join_all(answers).await.into_iter();
            told.filter_map(|(path, told)| told.then_some(path))
                .collect::<Vec<String>>()
        }
    };
    // Who may open them finds the hosts in all these, so the walk sees them.
    let opens = walk(OPERATOR).await;
    for path in [
        "/api/v1/apps",
        "/api/v1/services",
        "/api/v1/overview",
        "/api/v1/security",
        "/apps",
        "/shell",
        "/settings/sign_in",
    ] {
        assert!(opens.iter().any(|one| one == path), "{path}: {opens:?}");
    }
    assert_eq!(walk(VIEWER).await, Vec::<String>::new());
    assert_eq!(walk(MEMBER).await, Vec::<String>::new());

    // They are still there by their names, and what is nobody's in particular
    // whole.
    let apps = get_as(&server, "/api/v1/apps", VIEWER).await.unwrap();
    for told in ["\"Diary\"", "https://weather.example.org"] {
        assert!(apps.body.contains(told), "{told}: {}", apps.body);
    }
    let settings = get_as(&server, "/settings/sign_in", VIEWER).await.unwrap();
    assert_eq!(settings.status, StatusCode::OK);
    for told in ["Diary", "Service notes", "Open on the network"] {
        assert!(settings.body.contains(told), "{told}: {}", settings.body);
    }
}

#[tokio::test]
async fn no_mcp_tool_tells_the_host_of_an_application_that_is_only_known() {
    let server = server();
    let list = mcp(&server, VIEWER, "tools/list", json!({})).await.json();
    let tools = list["result"]["tools"].as_array().expect("tools");
    assert!(tools.len() > 20, "{tools:?}");
    for (token, opens) in [(OPERATOR, true), (VIEWER, false)] {
        let mut told = Vec::new();
        for tool in tools {
            let params = json!({ "name": tool["name"], "arguments": {} });
            let answer = mcp(&server, token, "tools/call", params).await;
            if answer.body.to_lowercase().contains(KEPT) {
                told.push(tool["name"].as_str().unwrap());
            }
        }
        if opens {
            assert!(told.contains(&"apps"), "{told:?}");
        } else {
            assert!(told.is_empty(), "{told:?}");
        }
    }
}
