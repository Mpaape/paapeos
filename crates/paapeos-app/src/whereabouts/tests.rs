use super::*;
use crate::Providers;
use paapeos_core::access::Subject;
use paapeos_core::async_trait;
use paapeos_core::config::{AppEntry, Config};
use paapeos_core::exposure::reach::{Published, PublishedRoutes, Route, RouteKind};
use paapeos_core::model::{ClusterNode, Principal, Role, Workload};
use paapeos_core::network::Source;
use paapeos_core::ports::{ClusterProvider, ProviderError, ProviderResult, Sourced};
use paapeos_core::service::ServiceInfo;
use paapeos_core::topology::{Entity, Relation};
use paapeos_core::whereabouts::{Front, Port, Program, Seen, Sight};
use std::sync::Mutex;
use std::time::Duration;

/// A cluster of two machines; `None` when it does not answer. Its wiki is on
/// the machines of the list.
struct Cluster(Mutex<Option<Vec<&'static str>>>);

#[async_trait]
impl ClusterProvider for Cluster {
    async fn sight(&self) -> ProviderResult<Sight> {
        let on = self.0.lock().unwrap().clone();
        let on = on.ok_or(ProviderError::Unauthorized("cluster: HTTP 403".into()))?;
        let runs = |node: &str| {
            let instance = Entity::new("instance", "system", format!("agent-{node}"));
            Relation::new(Layer::Compute, Entity::host(node), instance, "runs")
        };
        Ok(Sight {
            relations: vec![runs("rack-1"), runs("rack-2")],
            seen: Seen {
                programs: vec![Program {
                    name: "wiki.media".into(),
                    machines: on.iter().map(|one| one.to_string()).collect(),
                    ports: vec![Port::new(3000)],
                    fronts: vec![Front {
                        host: "wiki.example.org".into(),
                        path: "/".into(),
                        tls: true,
                        port: Some(3000),
                    }],
                    ..Program::default()
                }],
                nodes: [("192.0.2.11".parse().unwrap(), "rack-1".to_string())].into(),
                ..Seen::default()
            },
        })
    }

    fn names_programs(&self) -> bool {
        true
    }

    async fn nodes(&self) -> ProviderResult<Vec<ClusterNode>> {
        Ok(Vec::new())
    }

    async fn workloads(&self) -> ProviderResult<Vec<Workload>> {
        Ok(Vec::new())
    }

    async fn exposed_apps(&self) -> ProviderResult<Vec<App>> {
        Ok(Vec::new())
    }
}

/// A proxy on `door`, in front of a program on `store`.
struct Proxy;

#[async_trait]
impl PublishedRoutes for Proxy {
    async fn published(&self) -> ProviderResult<Published> {
        let photos = Route {
            source: String::new(),
            kind: RouteKind::Proxy,
            name: "photos".into(),
            hosts: vec!["photos.example.org".into()],
            service: None,
            addresses: vec!["192.0.2.40".into()],
            backends: vec!["192.0.2.30:2342".into()],
            public: None,
            sign_in: None,
            asks: Vec::new(),
            sign_in_by: None,
            tls: Some(true),
            may_take: Vec::new(),
            partial: false,
            allow_list: Vec::new(),
            client_address: None,
        };
        Ok(Published {
            routes: vec![photos],
            ..Published::default()
        })
    }
}

const FILE: &str = r#"
    [[inventory]]
    name = "store"
    address = "192.0.2.30"

    [[inventory]]
    name = "door"
    address = "192.0.2.40"

    [forward_auth.apps.board]
    host = "board.example.org"
    service = "board"

    [access.services.wiki]
    people = { ana = "open", bo = "discover" }
"#;

fn info(id: &str, url: Option<&str>, runs_on: Option<&str>) -> ServiceInfo {
    ServiceInfo {
        id: id.into(),
        name: id.into(),
        adapter: "web".into(),
        capabilities: Vec::new(),
        modules: Vec::new(),
        url: url.map(Into::into),
        runs_on: runs_on.map(Into::into),
        place: None,
        health_url: None,
        url_is_page: true,
    }
}

fn link(name: &str, url: &str) -> AppEntry {
    AppEntry {
        name: name.into(),
        url: url.into(),
        category: "apps".into(),
        place: None,
    }
}

fn lab(cluster: &Arc<Cluster>) -> Arc<Service> {
    let config = Config::from_toml(FILE).unwrap();
    let providers = Providers {
        cluster: vec![Sourced::new("cluster", cluster.clone())],
        routes: vec![Source {
            id: "proxy".into(),
            name: "Proxy".into(),
            port: Arc::new(Proxy),
        }],
        ..Providers::default()
    };
    let links = vec![
        link("Photos", "https://photos.example.org/today"),
        link("Notes", "http://notes.media.svc:8080"),
    ];
    let services = vec![
        info("wiki", Some("http://wiki.media.svc:3000"), Some("rack-1")),
        info("albums", Some("http://192.0.2.30:2342"), Some("the shelf")),
        info("board", Some("http://board.media.svc:80"), None),
        info("cluster", None, None),
    ];
    let service = Service::new(providers, links, Duration::from_secs(1))
        .with_services(services)
        .with_inventory(config.inventory.clone())
        .with_access(config.access.clone())
        .with_sign_in(&config.forward_auth.unwrap(), None, Vec::new());
    Arc::new(service)
}

async fn found(service: &Service, id: &str) -> Found {
    let all = service.services().await;
    let one = all.into_iter().find(|one| one.service.id == id);
    one.unwrap().found
}

fn read_again(service: &Service) {
    service.caches.relations.clear();
    service.caches.whereabouts.clear();
}

#[tokio::test]
async fn a_service_is_followed_to_its_machine_and_its_front_door() {
    let cluster = Arc::new(Cluster(Mutex::new(Some(vec!["rack-1"]))));
    let service = lab(&cluster);
    let wiki = found(&service, "wiki").await;
    assert_eq!(wiki.machines, ["rack-1"]);
    assert_eq!(wiki.opens.as_deref(), Some("https://wiki.example.org"));
    assert_eq!((wiki.inside, wiki.declared), (true, None));
    // It moved, and then there are two of it. The word that was written is
    // compared, and never used in place of what was found.
    *cluster.0.lock().unwrap() = Some(vec!["rack-2"]);
    read_again(&service);
    let moved = found(&service, "wiki").await;
    assert_eq!(moved.machines, ["rack-2"]);
    assert_eq!(moved.declared.as_deref(), Some("rack-1"));
    *cluster.0.lock().unwrap() = Some(vec!["rack-2", "rack-1"]);
    read_again(&service);
    let both = found(&service, "wiki").await;
    assert_eq!(both.machines, ["rack-1", "rack-2"]);
    assert_eq!(both.declared, None);
    // A cluster is its machines.
    let whole = found(&service, "cluster").await;
    assert_eq!(whole.machines, ["rack-1", "rack-2"]);
}

#[tokio::test]
async fn a_host_in_front_of_another_machine_is_not_the_proxys() {
    let cluster = Arc::new(Cluster(Mutex::new(Some(vec!["rack-1"]))));
    let service = lab(&cluster);
    let albums = found(&service, "albums").await;
    assert_eq!(albums.machines, ["store"]);
    assert_eq!(albums.opens.as_deref(), Some("https://photos.example.org"));
    assert_eq!((albums.inside, albums.declared), (false, None));
    let apps = service.apps().await;
    let apps = apps.ready().unwrap();
    assert_eq!(apps[0].found.machines, ["store"]);
    assert_eq!(apps[0].found.opens, None);
    // Nobody has this one: no machine, and no address to open.
    let notes = &apps[1];
    assert!(notes.found.machines.is_empty() && notes.found.inside);
    assert_eq!(notes.found.address(Some(&notes.url)), None);
}

#[tokio::test]
async fn without_the_cluster_its_programs_are_not_known() {
    let service = lab(&Arc::new(Cluster(Mutex::new(None))));
    // Before anything is read the configuration alone tells.
    let services = service.listed_services().await;
    let told = service.located(services, &service.last_whereabouts());
    let board = told.iter().find(|one| one.service.id == "board").unwrap();
    let host = Some("https://board.example.org");
    assert_eq!(board.found.opens.as_deref(), host);
    let wiki = found(&service, "wiki").await;
    assert_eq!((wiki.machines.len(), wiki.opens), (0, None));
    assert!(wiki.inside && wiki.declared.is_none());
    let board = found(&service, "board").await;
    assert_eq!(board.opens.as_deref(), host);
    // What does not need it is still known.
    assert_eq!(found(&service, "albums").await.machines, ["store"]);
}

#[tokio::test]
async fn who_may_not_open_a_service_is_not_told_where_it_is() {
    let service = lab(&Arc::new(Cluster(Mutex::new(Some(vec!["rack-1"])))));
    for (name, told) in [("ana", true), ("bo", false)] {
        let who = Principal {
            name: name.into(),
            role: Role::Member,
        };
        let subject = Subject::person(&who);
        let view = Arc::new(service.viewed(&service.visible_to(&subject)));
        let wiki = found(&view, "wiki").await;
        assert_eq!(!wiki.is_empty(), told, "{name}");
        // Nor is a member who may open it told of the machines, by what was
        // found or by what was written.
        assert!(!view.tells_machines() && wiki.machines.is_empty());
        assert_eq!(wiki.declared, None);
        let all = view.services().await;
        assert!(all.iter().all(|one| one.service.runs_on.is_none()));
    }
    let viewer = Principal {
        name: "eva".into(),
        role: Role::Viewer,
    };
    let visible = service.visible_to(&Subject::person(&viewer));
    let view = service.viewed(&visible);
    assert!(view.tells_machines());
}

/// The wiki has the same name in the cluster that does not answer: until it
/// does, nobody says which of the two it is.
#[tokio::test]
async fn a_silent_cluster_leaves_the_names_of_the_other_not_known() {
    let read = Arc::new(Cluster(Mutex::new(Some(vec!["rack-1"]))));
    let silent = Arc::new(Cluster(Mutex::new(None)));
    let providers = Providers {
        cluster: vec![
            Sourced::new("cluster", read),
            Sourced::new("other", silent.clone()),
        ],
        ..Providers::default()
    };
    let services = vec![info("wiki", Some("http://wiki.media.svc:3000"), None)];
    let service =
        Service::new(providers, Vec::new(), Duration::from_secs(1)).with_services(services);
    let wiki = found(&service, "wiki").await;
    assert_eq!((wiki.machines.len(), wiki.opens), (0, None));
    // Now it does, and has one too.
    *silent.0.lock().unwrap() = Some(vec!["rack-2"]);
    read_again(&service);
    assert!(found(&service, "wiki").await.machines.is_empty());
}
