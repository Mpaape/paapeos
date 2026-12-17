use super::certs::*;
use super::enforce::*;
use super::reach::*;
use super::*;
use crate::network::firewall::Opening;

fn house() -> House {
    House {
        domains: vec!["home.example.org".into()],
        networks: vec![Network::parse("192.0.2.0/24").unwrap()],
    }
}

fn subject(id: &str, url: &str) -> Subject {
    Subject {
        id: id.into(),
        name: id.into(),
        url: Some(url.into()),
    }
}

fn route(name: &str, host: &str) -> Route {
    Route {
        source: "cluster".into(),
        kind: RouteKind::Proxy,
        name: name.into(),
        hosts: vec![host.into()],
        service: None,
        addresses: vec!["192.0.2.30".into()],
        public: None,
        sign_in: None,
        allow_list: vec![],
        client_address: None,
    }
}

fn probe(url: &str) -> PageProbe {
    PageProbe {
        url: url.into(),
        answers: true,
        status: Some(200),
        plain_http: url.starts_with("http:"),
        asks_sign_in: Some(true),
        admin: false,
        password_field: false,
        error: None,
    }
}

fn observed(routes: Vec<Route>, probes: Vec<(&str, PageProbe)>) -> Observations {
    Observations {
        route_sources: 1,
        published: Published {
            routes,
            listeners: vec![],
        },
        unreadable: vec![],
        openings: None,
        probes: probes
            .into_iter()
            .map(|(id, p)| (id.to_string(), p))
            .collect(),
    }
}

const NOW: u64 = 2_000_000_000;

#[test]
fn a_house_service_behind_a_house_route_is_as_declared() {
    let url = "https://player.home.example.org";
    let services = [subject("player", url)];
    let seen = observed(
        vec![route("media/player", "player.home.example.org")],
        vec![("player", probe(url))],
    );
    let result = compare(&house(), &services, &[], &seen, NOW);
    let player = result.service("player").unwrap();
    assert_eq!(player.declared, Reach::House);
    assert_eq!(player.observed, Some(Reach::House));
    assert_eq!(player.status(), Status::AsDeclared, "{player:?}");
    assert_eq!(result.findings(), 0);
}

#[test]
fn a_tunnel_route_publishes_a_house_service_beyond_its_reach() {
    let url = "https://player.home.example.org";
    let mut tunnel = route("tunnel/player", "player.home.example.org");
    tunnel.kind = RouteKind::Tunnel;
    tunnel.addresses.clear();
    let seen = observed(vec![tunnel], vec![("player", probe(url))]);
    let result = compare(&house(), &[subject("player", url)], &[], &seen, NOW);
    assert_eq!(
        result.service("player").unwrap().findings,
        vec![Finding::PublishedBeyond {
            via: "tunnel".into(),
            name: "tunnel/player".into(),
            reach: Reach::Internet
        }]
    );
}

#[test]
fn a_route_on_an_internet_address_reaches_the_internet() {
    let url = "https://wiki.home.example.org";
    let mut public = route("docs/wiki", "wiki.home.example.org");
    public.addresses = vec!["203.0.113.5".into()];
    let seen = observed(vec![public.clone()], vec![("wiki", probe(url))]);
    let result = compare(&house(), &[subject("wiki", url)], &[], &seen, NOW);
    assert_eq!(result.findings(), 1);
    // Declared to the internet, behind sign-in: as declared.
    public.sign_in = Some(true);
    let seen = observed(vec![public], vec![("wiki", probe(url))]);
    let open = Declaration {
        service: "wiki".into(),
        reach: Reach::Internet,
        by: "owner".into(),
        at: NOW - 10,
        reason: "family abroad".into(),
        until: None,
    };
    let result = compare(&house(), &[subject("wiki", url)], &[open], &seen, NOW);
    assert_eq!(result.findings(), 0, "{result:?}");
}

#[test]
fn an_allow_list_holds_only_when_the_client_address_is_preserved() {
    let mut fenced = route("docs/wiki", "wiki.home.example.org");
    fenced.addresses = vec!["203.0.113.5".into()];
    fenced.allow_list = vec![Network::parse("192.0.2.0/24").unwrap()];
    fenced.client_address = Some(false);
    assert_eq!(route_reach(&house(), &fenced), Some(Reach::Internet));
    fenced.client_address = None;
    assert_eq!(route_reach(&house(), &fenced), Some(Reach::Internet));
    fenced.client_address = Some(true);
    assert_eq!(route_reach(&house(), &fenced), Some(Reach::House));
}

#[test]
fn a_route_reached_by_name_only_is_not_known_and_never_safe() {
    let url = "https://player.home.example.org";
    let mut named = route("media/player", "player.home.example.org");
    named.addresses = vec!["lb.example.org".into()];
    let seen = observed(vec![named], vec![("player", probe(url))]);
    let result = compare(&house(), &[subject("player", url)], &[], &seen, NOW);
    let player = result.service("player").unwrap();
    assert_eq!(player.status(), Status::NotKnown);
    assert_eq!(result.not_known(), 1);
}

#[test]
fn without_any_source_of_routes_nothing_is_said_to_stay_in_the_house() {
    let url = "https://player.home.example.org";
    let mut seen = observed(vec![], vec![("player", probe(url))]);
    seen.route_sources = 0;
    let result = compare(&house(), &[subject("player", url)], &[], &seen, NOW);
    assert_eq!(
        result.service("player").unwrap().unknown,
        vec![Unknown::NoRouteSource]
    );
    let mut seen = observed(vec![], vec![("player", probe(url))]);
    seen.unreadable = vec![("cluster".into(), "403".into())];
    let result = compare(&house(), &[subject("player", url)], &[], &seen, NOW);
    assert_eq!(result.service("player").unwrap().status(), Status::NotKnown);
}

#[test]
fn pages_without_sign_in_and_passwords_over_http_are_findings() {
    let url = "http://192.0.2.40:8080/admin";
    let mut open = probe(url);
    open.asks_sign_in = Some(false);
    open.admin = true;
    open.password_field = true;
    let seen = Observations {
        route_sources: 1,
        published: Published {
            routes: vec![],
            listeners: vec![Listener {
                source: "cluster".into(),
                name: "tools/router".into(),
                service: Some("router".into()),
                addresses: vec!["192.0.2.40".into()],
                ports: vec!["8080/TCP".into()],
            }],
        },
        unreadable: vec![],
        openings: None,
        probes: vec![("router".into(), open)],
    };
    let result = compare(&house(), &[subject("router", url)], &[], &seen, NOW);
    let slugs: Vec<&str> = result.services[0]
        .findings
        .iter()
        .map(Finding::slug)
        .collect();
    assert_eq!(
        slugs,
        [
            "open_without_sign_in",
            "admin_without_sign_in",
            "credentials_over_http"
        ]
    );
}

#[test]
fn an_opening_without_sign_in_in_front_and_an_ended_one_are_findings() {
    let url = "https://wiki.home.example.org";
    let mut page = probe(url);
    page.asks_sign_in = Some(false);
    let mut public = route("docs/wiki", "wiki.home.example.org");
    public.public = Some(true);
    let seen = observed(vec![public], vec![("wiki", page)]);
    let open = Declaration {
        service: "wiki".into(),
        reach: Reach::Internet,
        by: "owner".into(),
        at: NOW - 100,
        reason: String::new(),
        until: Some(NOW + 100),
    };
    let result = compare(
        &house(),
        &[subject("wiki", url)],
        std::slice::from_ref(&open),
        &seen,
        NOW,
    );
    assert_eq!(
        result.services[0].findings,
        vec![Finding::NoSignInInFront {
            reach: Reach::Internet
        }]
    );
    let result = compare(&house(), &[subject("wiki", url)], &[open], &seen, NOW + 200);
    assert_eq!(result.services[0].declared, Reach::House);
    assert_eq!(
        result.services[0].findings,
        vec![Finding::Ended { until: NOW + 100 }]
    );
}

#[test]
fn a_firewall_opening_to_the_service_reaches_the_internet() {
    let url = "https://192.0.2.50";
    let mut seen = observed(vec![], vec![("nas", probe(url))]);
    seen.openings = Some(vec![Opening {
        id: "7".into(),
        zone: "WAN".into(),
        protocol: "TCP".into(),
        port: "443".into(),
        from: "any".into(),
        to: "192.0.2.50".into(),
        forward: true,
        description: String::new(),
    }]);
    let result = compare(&house(), &[subject("nas", url)], &[], &seen, NOW);
    assert_eq!(result.services[0].findings[0].slug(), "published_beyond");
}

#[test]
fn the_latest_declaration_wins() {
    let at = |reach, at| Declaration {
        service: "s".into(),
        reach,
        by: "owner".into(),
        at,
        reason: String::new(),
        until: None,
    };
    let list = [at(Reach::Internet, 1), at(Reach::House, 2)];
    assert_eq!(latest(&list, "s").unwrap().reach, Reach::House);
    assert!(latest(&list, "t").is_none());
}

#[test]
fn constraints_are_judged_against_the_house() {
    let net = |t: &str| Network::parse(t).unwrap();
    let limited = NameConstraints {
        critical: true,
        permitted_names: vec!["home.example.org".into()],
        permitted_networks: vec![net("192.0.2.0/24")],
        excluded_networks: vec![net("::/0")],
        ..NameConstraints::default()
    };
    assert_eq!(judge(Some(&limited), &house()), Constraint::Limited);
    // Not critical.
    let soft = NameConstraints {
        critical: false,
        ..limited.clone()
    };
    assert_eq!(judge(Some(&soft), &house()), Constraint::NotCritical);
    // A name of someone else.
    let mut wide = limited.clone();
    wide.permitted_names.push("example.net".into());
    assert_eq!(
        judge(Some(&wide), &house()),
        Constraint::Wider {
            beyond: vec!["example.net".into()]
        }
    );
    // Only names constrained: every address remains open.
    let names_only = NameConstraints {
        critical: true,
        permitted_names: vec!["home.example.org".into()],
        ..NameConstraints::default()
    };
    assert_eq!(
        judge(Some(&names_only), &house()),
        Constraint::Wider {
            beyond: vec!["0.0.0.0/0".into(), "::/0".into()]
        }
    );
    // Every address excluded is as good as limited.
    let closed = NameConstraints {
        critical: true,
        permitted_names: vec!["home.example.org".into()],
        excluded_networks: vec![net("0.0.0.0/0"), net("::/0")],
        ..NameConstraints::default()
    };
    assert_eq!(judge(Some(&closed), &house()), Constraint::Limited);
    assert_eq!(judge(None, &house()), Constraint::Missing);
    assert_eq!(
        judge(Some(&limited), &House::default()),
        Constraint::NotKnown
    );
}

#[test]
fn issued_certificates_say_how_they_stand() {
    let issued = |end: Option<u64>, renew: Option<u64>, ready| Issued {
        name: "wiki".into(),
        scope: None,
        hosts: vec![],
        issuer: "house".into(),
        not_after: end,
        renew_at: renew,
        ready,
    };
    assert_eq!(
        issued(Some(NOW - 1), None, None).state(NOW),
        IssuedState::Expired
    );
    assert_eq!(
        issued(Some(NOW + 86_400), None, Some(true)).state(NOW),
        IssuedState::EndsSoon
    );
    assert_eq!(
        issued(Some(NOW + 60 * 86_400), Some(NOW - 7_200), Some(true)).state(NOW),
        IssuedState::RenewalLate
    );
    assert_eq!(
        issued(Some(NOW + 60 * 86_400), None, Some(false)).state(NOW),
        IssuedState::NotReady
    );
    assert_eq!(
        issued(Some(NOW + 60 * 86_400), None, Some(true)).state(NOW),
        IssuedState::Fine
    );
    assert_eq!(issued(None, None, None).state(NOW), IssuedState::NotKnown);
}

#[test]
fn pem_and_base64_round_trip() {
    let der: Vec<u8> = (0u8..=200).collect();
    assert_eq!(der_of(&pem(&der)), Some(der.clone()));
    assert_eq!(base64(b"ma"), "bWE=");
    assert_eq!(base64(b"m"), "bQ==");
    assert!(same_fingerprint(
        &fingerprint(&der),
        &fingerprint(&der).to_lowercase().replace(':', " ")
    ));
    assert!(!same_fingerprint("AB", "AB"));
}

#[test]
fn the_apple_profile_carries_the_certificate_and_a_stable_identity() {
    let der: Vec<u8> = (0u8..=50).collect();
    let profile = apple_profile("House <authority>", &der);
    assert!(profile.contains(&base64(&der)));
    assert!(profile.contains("com.apple.security.root"));
    assert!(profile.contains("House &lt;authority&gt;"));
    assert_eq!(profile, apple_profile("House <authority>", &der));
}

#[test]
fn networks_cover_and_contain() {
    let wide = Network::parse("192.0.2.0/24").unwrap();
    assert!(wide.covers(&Network::parse("192.0.2.128/25").unwrap()));
    assert!(!wide.covers(&Network::parse("192.0.0.0/16").unwrap()));
    assert!(wide.contains("::ffff:192.0.2.1".parse().unwrap()));
    assert_eq!(
        Network::parse("192.0.2.9/24").unwrap().to_string(),
        "192.0.2.0/24"
    );
    assert!(Network::parse("2001:db8::/32")
        .unwrap()
        .contains("2001:db8::1".parse().unwrap()));
    assert_eq!(
        host_of("https://[2001:db8::1]:8443/x").as_deref(),
        Some("2001:db8::1")
    );
    assert_eq!(
        host_of("http://user@NAS.home.example.org:80").as_deref(),
        Some("nas.home.example.org")
    );
}

#[test]
fn an_allow_list_is_refused_where_the_client_address_is_lost() {
    let mut r = route("media/player", "player.home.example.org");
    assert_eq!(
        allow_list_refusal(std::slice::from_ref(&r)).map(|r| r.slug()),
        Some("client_address_not_known")
    );
    r.client_address = Some(true);
    assert_eq!(allow_list_refusal(&[r]), None);
}
