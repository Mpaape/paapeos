//! The host of an application that somebody only knows is there (ADR 49, ADR
//! 85) is in no answer: every route of the catalog and every MCP tool, walked
//! as them. A child of `access_view_tests`, whose walk it uses.

use super::*;
use paapeos_core::exposure::certs::{CertificateIssuer, Issued, IssuerView};
use paapeos_core::exposure::reach::{Published, PublishedRoutes, Route};
use paapeos_core::model::{App, AppSource, ClusterNode, Health, IngressRoute, Workload};
use paapeos_core::network::{
    DnsFilter, FilterStatus, ListKind, LocalRecord, NameCount, NameRule, Protection, Source,
};
use paapeos_core::ports::ClusterProvider;
use paapeos_core::topology::{Entity, Layer, Relation};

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

/// A proxy, a cluster, a name server and an issuer of certificates that all
/// name both hosts, and one everybody opens.
struct Edge;

/// What each of them has: a name, and the hosts it answers for.
fn published() -> [(&'static str, Vec<String>); 4] {
    let host = |name: &str| format!("{name}.example.org");
    let (diary, notes) = (host("diary-kept-5k"), host("notes-kept-5k"));
    [
        ("diary", vec![diary]),
        ("notes", vec![notes.clone()]),
        ("weather", vec![host("weather")]),
        ("both", vec![notes, host("weather")]),
    ]
}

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
            checked_at: None,
        });
        Ok(apps.to_vec())
    }
    async fn ingresses(&self) -> ProviderResult<Vec<IngressRoute>> {
        let routes = published().map(|(name, hosts)| IngressRoute {
            namespace: "web".into(),
            name: name.into(),
            class: None,
            hosts,
            tls: true,
            addresses: Vec::new(),
        });
        Ok(routes.to_vec())
    }
    async fn relations(&self) -> ProviderResult<Vec<Relation>> {
        let mut all = Vec::new();
        for (name, hosts) in published() {
            all.extend(hosts.into_iter().map(|host| {
                let (from, to) = (
                    Entity::new("dns", "", host),
                    Entity::new("ingress", "web", name),
                );
                Relation::new(Layer::Applications, from, to, "ingress")
            }));
        }
        Ok(all)
    }
}

#[async_trait]
impl CertificateIssuer for Edge {
    async fn view(&self) -> ProviderResult<IssuerView> {
        let issued = published().map(|(name, hosts)| Issued {
            name: name.into(),
            scope: Some("web".into()),
            hosts,
            issuer: "public".into(),
            // Ended, so that it needs attention too.
            not_after: Some(1),
            renew_at: None,
            ready: None,
        });
        Ok(IssuerView {
            issuers: Vec::new(),
            issued: issued.to_vec(),
        })
    }
}

#[async_trait]
impl DnsFilter for Edge {
    async fn status(&self) -> ProviderResult<FilterStatus> {
        Ok(FilterStatus {
            protection: Protection::On,
            resumes_in_seconds: None,
            queries: 1,
            blocked: 0,
        })
    }
    async fn top_blocked(&self, _: usize) -> ProviderResult<Vec<NameCount>> {
        Ok(Vec::new())
    }
    async fn records(&self) -> ProviderResult<Vec<LocalRecord>> {
        let names = published().into_iter().flat_map(|(_, hosts)| hosts);
        let records = names.map(|name| LocalRecord {
            name,
            answer: "192.0.2.10".into(),
        });
        Ok(records.collect())
    }
    async fn rules(&self) -> ProviderResult<Vec<NameRule>> {
        Ok(Vec::new())
    }
    async fn pause(&self, _: Duration) -> ProviderResult<()> {
        Ok(())
    }
    async fn resume(&self) -> ProviderResult<()> {
        Ok(())
    }
    async fn add_record(&self, _: &LocalRecord) -> ProviderResult<()> {
        Ok(())
    }
    async fn remove_record(&self, _: &LocalRecord) -> ProviderResult<()> {
        Ok(())
    }
    async fn set_rule(&self, _: &str, _: Option<ListKind>) -> ProviderResult<()> {
        Ok(())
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
    providers
        .filters
        .push(Source::new("names", "Names", edge.clone()));
    providers
        .issuers
        .push(Source::new("issuer", "Issuer", edge.clone()));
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
    // The walk only knows these by a wrong name.
    let named = [
        "/settings/sign_in",
        "/network/filters/names",
        "/api/v1/network/filters/names",
    ];
    let pages = || {
        let all = reads().into_iter().map(|path| filled(path, "1"));
        all.chain(named.map(str::to_string))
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
        "/api/v1/network",
        "/api/v1/infra/topology",
        "/apps",
        "/network",
        "/security",
        "/shell",
    ]
    .into_iter()
    .chain(named)
    {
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
    for path in [
        "/api/v1/network",
        "/api/v1/infra/topology",
        "/api/v1/security",
        "/api/v1/network/filters/names",
    ] {
        let answer = get_as(&server, path, VIEWER).await.unwrap();
        let told = answer.body.contains("weather.example.org");
        assert!(told, "{path}: {}", answer.body);
    }
    let network = get_as(&server, "/api/v1/network", VIEWER).await.unwrap();
    let whole = "\"name\":\"both\",\"class\":null,\"hosts\":[\"weather.example.org\"]";
    assert!(network.body.contains(whole), "{}", network.body);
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
