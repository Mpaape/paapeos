use super::*;
use crate::exposure::reach::{Published, Route, RouteKind};
use crate::service::ServiceInfo;

fn ip(text: &str) -> IpAddr {
    text.parse().unwrap()
}

fn front(host: &str, path: &str, tls: bool) -> Front {
    Front {
        host: host.into(),
        path: path.into(),
        tls,
        port: None,
    }
}

/// A port that `by`, one of the programs of an instance, answers at.
fn answered(port: u16, by: &str) -> Port {
    Port {
        answers: Some(by.into()),
        ..Port::new(port)
    }
}

fn program(name: &str, machines: &[&str], port: u16) -> Program {
    Program {
        name: name.into(),
        workloads: [name.to_string()].into(),
        machines: machines.iter().map(|one| one.to_string()).collect(),
        ports: vec![answered(port, "main")],
        ..Program::default()
    }
}

/// Two machines of a cluster, whose proxy answers at an address of its own.
fn cluster(programs: Vec<Program>) -> Clues {
    let mut proxy = program("proxy.system", &["rack-1"], 443);
    proxy.network = vec!["192.0.2.50".into()];
    let mut clues = Clues::default();
    clues.cluster(
        "cluster",
        vec!["rack-1".into(), "rack-2".into()],
        Seen {
            programs: [programs, vec![proxy]].concat(),
            nodes: [
                (ip("192.0.2.11"), "rack-1".into()),
                (ip("192.0.2.12"), "rack-2".into()),
            ]
            .into(),
            instances: [(ip("198.51.100.9"), "rack-2".into())].into(),
            entrances: [ip("192.0.2.50")].into(),
            ours: false,
        },
    );
    clues
}

fn route(host: &str, backends: &[&str], tls: bool) -> Route {
    Route {
        source: "proxy".into(),
        kind: RouteKind::Proxy,
        name: host.into(),
        hosts: vec![host.into()],
        service: None,
        addresses: vec!["192.0.2.40".into()],
        backends: backends.iter().map(|one| one.to_string()).collect(),
        public: None,
        sign_in: None,
        asks: Vec::new(),
        sign_in_by: None,
        tls: Some(tls),
        may_take: Vec::new(),
        partial: false,
        allow_list: Vec::new(),
        client_address: None,
    }
}

fn proxied(routes: Vec<Route>) -> Published {
    Published {
        routes,
        ..Published::default()
    }
}

fn machines(clues: &Clues, url: &str) -> Vec<String> {
    clues.at(Some(url), None).machines
}

fn opens(clues: &Clues, url: &str) -> Option<String> {
    let found = clues.at(Some(url), None);
    found.address(Some(url)).map(str::to_string)
}

#[test]
fn every_address_of_a_program_leads_to_its_machines() {
    let mut wiki = program("wiki.media", &["rack-1", "rack-2"], 3000);
    wiki.own = vec![ip("198.51.100.70")];
    wiki.network = vec!["192.0.2.51".into()];
    wiki.ports[0].node = Some(30300);
    wiki.fronts = vec![front("wiki.example.org", "/", true)];
    let clues = cluster(vec![wiki]);
    for url in [
        "http://wiki.media.svc:3000",
        "http://wiki.media.svc.cluster.local:3000/start",
        "http://198.51.100.70:3000",
        "http://192.0.2.51:3000",
        // A port of every machine is of the program, not of the machine asked.
        "http://192.0.2.11:30300",
        "https://wiki.example.org/start",
    ] {
        assert_eq!(machines(&clues, url), ["rack-1", "rack-2"], "{url}");
    }
    assert_eq!(machines(&clues, "http://192.0.2.12:9100"), ["rack-2"]);
    assert_eq!(machines(&clues, "http://198.51.100.9:3000"), ["rack-2"]);
    // Another port of the address on the network is nobody's.
    for url in ["http://192.0.2.51:8080", "http://notes.media.svc:3000"] {
        assert!(machines(&clues, url).is_empty(), "{url}");
    }
}

#[test]
fn a_host_is_opened_by_the_path_that_leads_to_the_program() {
    let mut site = program("site.shop", &["rack-1"], 80);
    site.fronts = vec![
        front("*.example.org", "/", true),
        front("shop.example.org", "/", true),
        front("a.example.org", "/", false),
    ];
    let mut api = program("api.shop", &["rack-2"], 8080);
    api.fronts = vec![front("shop.example.org", "/api", true)];
    let clues = cluster(vec![site, api]);
    let of = |url| opens(&clues, url).unwrap();
    assert_eq!(of("http://site.shop.svc"), "https://shop.example.org");
    let door = "https://shop.example.org/api";
    assert_eq!(of("http://api.shop.svc:8080"), door);
    // The longest path decides, as in the proxy.
    assert_eq!(
        machines(&clues, "https://shop.example.org/api/v1"),
        ["rack-2"]
    );
    assert_eq!(
        machines(&clues, "https://shop.example.org/apis"),
        ["rack-1"]
    );
    // What is a host already stays as it was written.
    let own = "https://shop.example.org/today";
    assert_eq!(of(own), own);
}

#[test]
fn two_names_of_one_workload_have_one_front_door() {
    let mut page = program("wiki.media", &["rack-1"], 80);
    page.fronts = vec![front("wiki.example.org", "/", false)];
    let mut inner = program("wiki-api.media", &["rack-1"], 3000);
    inner.workloads = page.workloads.clone();
    let clues = cluster(vec![page, inner, program("db.media", &["rack-1"], 5432)]);
    let door = Some("http://wiki.example.org".to_string());
    assert_eq!(opens(&clues, "http://wiki-api.media.svc:3000"), door);
    // One with no door has no address to open, and says so.
    assert_eq!(opens(&clues, "http://db.media.svc:5432"), None);
    assert!(clues.at(Some("http://db.media.svc:5432"), None).inside);
}

#[test]
fn a_name_without_programs_leads_where_it_sends() {
    let mut nas = program("nas.media", &[], 8096);
    nas.outside = vec!["192.0.2.30:8096".into()];
    nas.fronts = vec![front("films.example.org", "/", true)];
    let mut public = program("cloud.media", &[], 443);
    public.outside = vec!["cloud.example.com".into()];
    let mut clues = cluster(vec![nas, public, program("lost.media", &[], 80)]);
    clues.declared("store", Some(ip("192.0.2.30")));
    for url in ["http://nas.media.svc:8096", "https://films.example.org"] {
        assert_eq!(machines(&clues, url), ["store"], "{url}");
    }
    for url in ["https://cloud.media.svc", "http://lost.media.svc"] {
        assert!(machines(&clues, url).is_empty(), "{url}");
    }
}

#[test]
fn a_host_in_front_of_a_program_on_another_machine() {
    let mut clues = Clues::default();
    clues.declared("door", Some(ip("192.0.2.40")));
    clues.held("store", [ip("192.0.2.30"), ip("127.0.0.1")]);
    clues.published(proxied(vec![
        route("photos.example.org", &["192.0.2.30:2342"], true),
        route("plain.example.org", &["192.0.2.30:81"], false),
        route("two.example.org", &["192.0.2.30:82"], true),
        route("two.example.org", &["192.0.2.40:83"], true),
        route("gone.example.org", &["192.0.2.99:80"], true),
    ]));
    for name in ["photos.example.org", "gone.example.org", "new.example.org"] {
        clues.resolves(name, ip("192.0.2.40"));
    }
    clues.resolves("printer.example.org", ip("192.0.2.30"));
    assert_eq!(machines(&clues, "https://photos.example.org"), ["store"]);
    assert_eq!(machines(&clues, "http://printer.example.org"), ["store"]);
    // The proxy takes these in, and nobody tells where the program is.
    for url in [
        "https://gone.example.org",
        "https://new.example.org",
        "https://two.example.org",
    ] {
        assert!(machines(&clues, url).is_empty(), "{url}");
    }
    let of = |url| opens(&clues, url).unwrap();
    assert_eq!(of("http://192.0.2.30:2342"), "https://photos.example.org");
    assert_eq!(of("http://192.0.2.30:81"), "http://plain.example.org");
    // A host that leads to two programs is the door of neither.
    for own in ["http://192.0.2.30:82", "http://192.0.2.30:9000"] {
        assert_eq!(of(own), own);
    }
    // Asked by its own address, the proxy is the program.
    assert_eq!(machines(&clues, "http://192.0.2.40:8080"), ["door"]);
}

#[test]
fn a_tunnel_that_hands_to_the_proxy_does_not_name_its_machine() {
    let mut clues = cluster(Vec::new());
    let mut tunnel = route("wiki.example.org", &["proxy.system.svc:443"], true);
    tunnel.kind = RouteKind::Tunnel;
    tunnel.addresses = Vec::new();
    clues.published(proxied(vec![tunnel]));
    assert!(machines(&clues, "https://wiki.example.org").is_empty());
    assert_eq!(machines(&clues, "https://proxy.system.svc"), ["rack-1"]);
}

#[test]
fn the_configured_door_comes_first() {
    let mut wiki = program("wiki.media", &["rack-1"], 3000);
    wiki.fronts = vec![front("other.example.org", "/", true)];
    let clues = cluster(vec![wiki]);
    let door = |url| clues.at(url, Some("wiki.example.org")).opens;
    let host = Some("https://wiki.example.org".to_string());
    assert_eq!(door(Some("http://wiki.media.svc:3000/start")), host);
    assert_eq!(door(None), host);
    let page = Some("https://wiki.example.org/start?a=1".to_string());
    assert_eq!(door(Some("http://wiki.example.org:80/start?a=1")), page);
    // It is that address already.
    assert_eq!(door(Some("https://wiki.example.org/start")), None);
}

#[test]
fn an_address_that_two_machines_hold_is_of_neither() {
    let mut clues = Clues::default();
    clues.held("alfa", [ip("192.0.2.21"), ip("192.0.2.60")]);
    clues.held("beta", [ip("192.0.2.22"), ip("192.0.2.60")]);
    assert_eq!(machines(&clues, "http://192.0.2.21"), ["alfa"]);
    assert!(machines(&clues, "http://192.0.2.60").is_empty());
    assert!(machines(&clues, "http://127.0.0.1:8080").is_empty());
    assert_eq!(machines(&clues, "http://ALFA:8080"), ["alfa"]);
    // The operator said whose it is.
    clues.declared("shared", Some(ip("192.0.2.60")));
    assert_eq!(machines(&clues, "http://192.0.2.60"), ["shared"]);
}

fn service(id: &str, url: Option<&str>, runs_on: Option<&str>) -> ServiceInfo {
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

#[test]
fn what_is_declared_is_a_word_and_what_is_found_wins() {
    let mut clues = cluster(vec![program("wiki.media", &["rack-2"], 3000)]);
    // The operator calls the first machine of the cluster by another name.
    clues.declared("tower", Some(ip("192.0.2.11")));
    let url = Some("http://wiki.media.svc:3000");
    let said = |word| clues.service(&service("wiki", url, Some(word)), None);
    for word in ["cluster, media", "rack-2", "RACK-2", "nowhere"] {
        assert_eq!(said(word).declared, None, "{word}");
        assert_eq!(said(word).machines, ["rack-2"]);
    }
    for word in ["rack-1", "Tower"] {
        assert_eq!(said(word).declared.as_deref(), Some("tower"), "{word}");
    }
    // Nothing was found, so nothing disagrees.
    let lost = service("lost", Some("http://lost.media.svc"), Some("tower"));
    assert!(clues.service(&lost, None).declared.is_none());
    // A cluster is all of its machines.
    let whole = service("cluster", Some("https://192.0.2.11:6443"), None);
    assert_eq!(clues.service(&whole, None).machines, ["rack-2", "tower"]);
}

#[test]
fn what_nobody_told_is_not_known() {
    let clues = Clues::default();
    for url in [
        "http://wiki.media.svc:3000",
        "http://192.0.2.21:3000",
        "https://wiki.example.org",
        "smb://192.0.2.20/films",
        "",
    ] {
        assert!(machines(&clues, url).is_empty(), "{url}");
    }
    assert!(clues.at(None, None).is_empty());
    let own = "http://192.0.2.21:3000";
    assert!(clues.at(Some(own), None).is_empty());
    let text = serde_json::to_string(&Found::default()).unwrap();
    assert_eq!(text, "{}");
}

/// Two programs of one instance, each at its port: the host in front of the
/// first is no way to the second.
#[test]
fn a_program_beside_another_has_not_its_front_door() {
    let mut torrents = program("torrents.media", &["rack-1"], 8080);
    torrents.fronts = vec![front("torrents.example.org", "/", true)];
    let mut search = program("search.media", &["rack-1"], 9696);
    search.workloads = torrents.workloads.clone();
    for by in [Some("search".to_string()), None] {
        search.ports[0].answers = by;
        let clues = cluster(vec![torrents.clone(), search.clone()]);
        assert_eq!(opens(&clues, "http://search.media.svc:9696"), None);
        let own = opens(&clues, "http://torrents.media.svc:8080");
        assert_eq!(own.as_deref(), Some("https://torrents.example.org"));
    }
    // Both behind one name, each with a host of its own.
    torrents.ports.push(answered(9696, "search"));
    let to = |host: &str, port| Front {
        port: Some(port),
        ..front(host, "/", true)
    };
    torrents.fronts = vec![to("t.example.org", 8080), to("search.example.org", 9696)];
    let clues = cluster(vec![torrents]);
    let own = opens(&clues, "http://torrents.media.svc:9696");
    assert_eq!(own.as_deref(), Some("https://search.example.org"));
    // A port that it does not have is of nobody.
    assert_eq!(opens(&clues, "http://torrents.media.svc:22"), None);
}

/// A program on the network of its machine shares its address with others.
#[test]
fn a_program_on_the_network_of_its_machine_is_told_by_its_port() {
    let mut home = program("home.lab", &["rack-1"], 8123);
    home.instances = [ip("192.0.2.11")].into();
    let inside = "http://home.lab.svc:8123";
    let mut clues = cluster(vec![home.clone()]);
    let other = route("other.example.org", &["192.0.2.11:9000"], true);
    clues.published(proxied(vec![other.clone()]));
    assert_eq!(opens(&clues, inside), None);
    let own = route("home.example.org", &["192.0.2.11:8123"], true);
    clues.published(proxied(vec![other, own]));
    for url in [inside, "http://192.0.2.11:8123"] {
        let door = opens(&clues, url);
        assert_eq!(door.as_deref(), Some("https://home.example.org"), "{url}");
    }
    // And its ingress is the door of its address on that machine too.
    home.fronts = vec![front("lab.example.org", "/", true)];
    let clues = cluster(vec![home]);
    let door = opens(&clues, "http://192.0.2.11:8123");
    assert_eq!(door.as_deref(), Some("https://lab.example.org"));
}

/// The program left the cluster and its ingress did not: the host leads to
/// another machine, and is neither here nor a way in here.
#[test]
fn an_ingress_that_stayed_behind_is_not_believed() {
    const HOST: &str = "https://wiki.example.org";
    const INSIDE: &str = "http://wiki.media.svc:3000";
    let mut wiki = program("wiki.media", &["rack-1"], 3000);
    wiki.fronts = vec![front("wiki.example.org", "/", true)];
    let before = || {
        let mut clues = cluster(vec![wiki.clone()]);
        clues.declared("store", Some(ip("192.0.2.30")));
        clues
    };
    let mut clues = before();
    clues.resolves("wiki.example.org", ip("192.0.2.30"));
    assert_eq!(machines(&clues, HOST), ["store"]);
    assert_eq!(opens(&clues, INSIDE), None);
    assert_eq!(machines(&clues, INSIDE), ["rack-1"]);
    // A proxy there that hands the host on to the cluster is another thing.
    let mut handed = route("wiki.example.org", &["192.0.2.50:443"], true);
    handed.addresses = vec!["192.0.2.30".into()];
    clues.published(proxied(vec![handed]));
    assert_eq!(machines(&clues, HOST), ["rack-1"]);
    assert_eq!(opens(&clues, INSIDE).as_deref(), Some(HOST));
    // An address that nobody says whose it is contradicts nothing.
    let mut clues = before();
    clues.resolves("wiki.example.org", ip("203.0.113.9"));
    assert_eq!(opens(&clues, INSIDE).as_deref(), Some(HOST));
    // Without the name servers, another proxy that has the host is enough.
    let mut clues = before();
    clues.published(proxied(vec![route(
        "wiki.example.org",
        &["192.0.2.30:3000"],
        true,
    )]));
    assert_eq!(machines(&clues, HOST), ["store"]);
    assert_eq!(opens(&clues, INSIDE), None);
}

/// Who answers for several names tells them apart, and may pass each on.
#[test]
fn a_name_that_leads_to_a_proxy_nobody_reads_is_not_of_its_machine() {
    let mut clues = Clues::default();
    clues.declared("door", Some(ip("192.0.2.40")));
    clues.resolves("wiki.example.org", ip("192.0.2.40"));
    clues.resolves("door.example.org", ip("192.0.2.40"));
    assert_eq!(machines(&clues, "https://wiki.example.org"), ["door"]);
    clues.resolves("photos.example.org", ip("192.0.2.40"));
    assert!(machines(&clues, "https://wiki.example.org").is_empty());
    // One that did not answer may be there, whatever else is.
    let mut clues = Clues::default();
    clues.declared("door", Some(ip("192.0.2.40")));
    for name in ["*.example.org", "door.example.org", "wiki.example.com"] {
        clues.resolves(name, ip("192.0.2.40"));
    }
    assert!(machines(&clues, "https://any.example.org").is_empty());
    clues.proxy_is_silent();
    assert!(machines(&clues, "https://wiki.example.com").is_empty());
    // Its own name, and a port that no proxy shares, are of the machine.
    for url in ["https://door.example.org", "http://wiki.example.com:3000"] {
        assert_eq!(machines(&clues, url), ["door"], "{url}");
    }
}

/// Two clusters give the same names, and one of them may be silent.
#[test]
fn a_name_that_two_clusters_may_have_is_of_neither() {
    const INSIDE: &str = "http://wiki.media.svc:3000";
    let of = |machine: &str, ours| {
        let mut wiki = program("wiki.media", &[machine], 3000);
        wiki.fronts = vec![front(&format!("{machine}.example.org"), "/", true)];
        Seen {
            programs: vec![wiki],
            ours,
            ..Seen::default()
        }
    };
    let mut clues = Clues::default();
    clues.cluster("one", Vec::new(), of("rack-1", false));
    assert_eq!(machines(&clues, INSIDE), ["rack-1"]);
    clues.cluster_is_silent();
    assert!(machines(&clues, INSIDE).is_empty());
    assert_eq!(opens(&clues, INSIDE), None);
    let mut clues = Clues::default();
    clues.cluster("one", Vec::new(), of("rack-1", false));
    clues.cluster("two", Vec::new(), of("rack-2", false));
    assert!(machines(&clues, INSIDE).is_empty());
    // A name of a cluster is of the one that this server runs in.
    clues.cluster("two", Vec::new(), of("rack-2", true));
    clues.cluster_is_silent();
    assert_eq!(machines(&clues, INSIDE), ["rack-2"]);
    let door = opens(&clues, INSIDE);
    assert_eq!(door.as_deref(), Some("https://rack-2.example.org"));
}

/// Machines of two clusters may be called alike, and as one of the inventory.
#[test]
fn machines_that_are_called_alike_are_told_by_their_addresses() {
    let mut clues = Clues::default();
    for (id, name, at) in [("one", "a.x", "192.0.2.11"), ("two", "b.x", "192.0.2.12")] {
        let seen = Seen {
            programs: vec![program(name, &["node-1"], 80)],
            nodes: [(ip(at), "node-1".to_string())].into(),
            ..Seen::default()
        };
        clues.cluster(id, vec!["node-1".into()], seen);
    }
    clues.declared("tower", Some(ip("192.0.2.11")));
    clues.declared("node-1", Some(ip("192.0.2.12")));
    assert_eq!(machines(&clues, "http://a.x.svc"), ["tower"]);
    assert_eq!(machines(&clues, "http://b.x.svc"), ["node-1"]);
    // Two of the inventory at one address: whose it is is not told.
    clues.declared("shelf", Some(ip("192.0.2.11")));
    assert!(machines(&clues, "http://192.0.2.11:9100").is_empty());
}

/// A route that takes some pages is no front door, and does not close the one
/// that takes the others.
#[test]
fn a_route_of_some_pages_opens_nothing() {
    const OWN: &str = "http://192.0.2.30:3000";
    let mut some = route("tools.example.org", &["192.0.2.30:3000"], true);
    some.partial = true;
    let mut clues = Clues::default();
    clues.declared("store", Some(ip("192.0.2.30")));
    clues.declared("guard", Some(ip("192.0.2.31")));
    clues.published(proxied(vec![some]));
    assert_eq!(opens(&clues, OWN).as_deref(), Some(OWN));
    let mut sign_in = route("wiki.example.org", &["192.0.2.31:9000"], true);
    sign_in.partial = true;
    let whole = route("wiki.example.org", &["192.0.2.30:3000"], true);
    clues.published(proxied(vec![sign_in, whole]));
    let door = Some("https://wiki.example.org");
    assert_eq!(opens(&clues, OWN).as_deref(), door);
    assert_eq!(machines(&clues, "https://wiki.example.org"), ["store"]);
}

/// Where a service sends is written in a list that the role does not grant:
/// what the proxy says of its host is enough.
#[test]
fn a_service_whose_address_was_not_read_is_where_its_proxy_sends() {
    const INSIDE: &str = "http://nas.media.svc:8096";
    let mut nas = program("nas.media", &[], 8096);
    nas.workloads.clear();
    nas.fronts = vec![front("films.example.org", "/", true)];
    let read = |untold| {
        let nas = Program {
            untold,
            ..nas.clone()
        };
        let mut clues = cluster(vec![nas]);
        clues.declared("store", Some(ip("192.0.2.30")));
        clues.published(proxied(vec![route(
            "films.example.org",
            &["192.0.2.30:8096"],
            true,
        )]));
        clues
    };
    let clues = read(true);
    assert_eq!(machines(&clues, INSIDE), ["store"]);
    let door = Some("https://films.example.org");
    assert_eq!(opens(&clues, INSIDE).as_deref(), door);
    // One that was put to rest is nowhere, and its host is of another now.
    let clues = read(false);
    assert!(machines(&clues, INSIDE).is_empty());
    assert_eq!(opens(&clues, INSIDE), None);
    // Asked by its address, it has the host of the name that sends to it.
    nas.outside = vec!["192.0.2.30:8096".into()];
    let clues = cluster(vec![nas.clone()]);
    assert_eq!(opens(&clues, "http://192.0.2.30:8096").as_deref(), door);
    let other = "http://192.0.2.30:9000";
    assert_eq!(opens(&clues, other).as_deref(), Some(other));
}

#[test]
fn a_name_says_which_instance_and_a_pattern_says_none() {
    let mut wiki = program("wiki.media", &["rack-1", "rack-2"], 3000);
    wiki.each = [
        ("wiki-0".to_string(), "rack-1".to_string()),
        ("wiki-1".to_string(), "rack-2".to_string()),
    ]
    .into();
    let mut any = program("any.media", &["rack-1"], 80);
    any.fronts = vec![front("*.example.org", "/", true)];
    let mut clues = cluster(vec![wiki, any]);
    let at = |name: &str| machines(&clues, &format!("http://{name}wiki.media.svc:3000"));
    assert_eq!(at("wiki-1."), ["rack-2"]);
    assert!(at("wiki-7.").is_empty());
    assert_eq!(at(""), ["rack-1", "rack-2"]);
    // A cluster has it, and no name server: a browser has no way there.
    let short = "http://wiki.media:3000";
    assert_eq!(machines(&clues, short), ["rack-1", "rack-2"]);
    assert_eq!(opens(&clues, short), None);
    // A host that a proxy writes comes before the pattern of an ingress.
    assert_eq!(machines(&clues, "https://photos.example.org"), ["rack-1"]);
    clues.declared("store", Some(ip("192.0.2.30")));
    clues.published(proxied(vec![route(
        "photos.example.org",
        &["192.0.2.30:2342"],
        true,
    )]));
    assert_eq!(machines(&clues, "https://photos.example.org"), ["store"]);
}
