use super::*;
use crate::exposure::reach::Route;

fn ip(text: &str) -> IpAddr {
    text.parse().unwrap()
}

fn front(host: &str, path: &str, tls: bool) -> Front {
    Front {
        host: host.into(),
        path: path.into(),
        tls,
    }
}

fn program(name: &str, machines: &[&str], port: u16) -> Program {
    Program {
        name: name.into(),
        workloads: [name.to_string()].into(),
        machines: machines.iter().map(|one| one.to_string()).collect(),
        ports: vec![port],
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
    wiki.node_ports = vec![30300];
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
