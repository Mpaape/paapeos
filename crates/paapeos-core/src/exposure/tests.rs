use super::certs::*;
use super::enforce::*;
use super::reach::*;
use super::*;
use crate::forward_auth::AskedAt;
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
        backends: vec![],
        public: None,
        sign_in: None,
        allow_list: vec![],
        client_address: None,
        asks: Vec::new(),
        sign_in_by: None,
        tls: None,
        may_take: Vec::new(),
        partial: false,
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

fn public_route(name: &str, host: &str) -> Route {
    Route {
        kind: RouteKind::Tunnel,
        public: Some(true),
        ..route(name, host)
    }
}

#[test]
fn a_public_route_to_no_service_is_open_and_only_declared_for_the_internet() {
    let house = house();
    let seen = observed(
        vec![
            public_route("tunnel/docs", "docs.example.org"),
            public_route("tunnel/graphs", "graphs.example.org"),
        ],
        vec![],
    );
    let declared = Declaration {
        service: "graphs.example.org".into(),
        reach: Reach::Internet,
        by: "owner".into(),
        at: NOW - 10,
        reason: String::new(),
        until: None,
    };
    let open = open_routes(
        &house,
        &[subject("wiki", "https://wiki.home.example.org")],
        &[declared],
        &seen,
        NOW,
    );
    assert_eq!(open.len(), 2);
    assert_eq!(open[0].host, "docs.example.org");
    assert!(!open[0].declared);
    assert_eq!(open[0].service, "tunnel/docs");
    assert_eq!(open[1].host, "graphs.example.org");
    assert!(open[1].declared);
    // A route to a registered service is not an address apart.
    let seen = observed(
        vec![public_route("tunnel/wiki", "wiki.home.example.org")],
        vec![],
    );
    let open = open_routes(
        &house,
        &[subject("wiki", "https://wiki.home.example.org")],
        &[],
        &seen,
        NOW,
    );
    assert!(open.is_empty());
}

fn observed(routes: Vec<Route>, probes: Vec<(&str, PageProbe)>) -> Observations {
    Observations {
        route_sources: 1,
        published: Published {
            routes,
            ..Published::default()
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
            cluster: vec![],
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
fn a_backend_is_a_service_only_with_the_same_host_and_port() {
    let url = "http://192.0.2.10:3000";
    let leads = |url: &str, backend: &str| {
        let mut tunnel = route("tunnel/wiki", "wiki.example.org");
        tunnel.kind = RouteKind::Tunnel;
        tunnel.addresses.clear();
        tunnel.backends = vec![backend.into()];
        let seen = observed(vec![tunnel], vec![("wiki", probe(url))]);
        let result = compare(&house(), &[subject("wiki", url)], &[], &seen, NOW);
        result.services[0].observed == Some(Reach::Internet)
    };
    assert!(leads(url, "192.0.2.10:3000"));
    // Another service of the same machine, and a backend without a port.
    assert!(!leads(url, "192.0.2.10:3001"));
    assert!(!leads(url, "192.0.2.10"));
    assert!(!leads(url, "192.0.2.11:3000"));
    // The port a scheme stands for.
    assert!(leads("https://wiki.lan/start", "WIKI.lan:443"));
    assert!(leads("http://wiki.lan", "wiki.lan:80"));
    assert!(!leads("https://wiki.lan", "wiki.lan:80"));
    assert!(leads("http://[2001:db8::10]:3000", "[2001:db8::10]:3000"));
    // The proxy's own machine is not paapeOS's.
    assert!(!leads("http://localhost:3000", "localhost:3000"));
    assert!(!leads("http://127.0.0.1:3000", "127.0.0.1:3000"));
}

fn forward(port: &str, to: &str) -> Opening {
    Opening {
        id: "7".into(),
        zone: "WAN".into(),
        protocol: "TCP".into(),
        port: port.into(),
        from: "any".into(),
        to: to.into(),
        forward: true,
        description: String::new(),
    }
}

#[test]
fn a_forward_to_the_proxy_publishes_every_service_behind_it() {
    let services = [
        subject("player", "https://player.home.example.org"),
        subject("wiki", "http://192.0.2.10:3000"),
        subject("nas", "https://192.0.2.50"),
    ];
    let mut wiki = route("wiki", "wiki.home.example.org");
    wiki.backends = vec!["192.0.2.10:3000".into()];
    let found = |routes: Vec<Route>, opening: Opening| -> Vec<String> {
        let mut seen = observed(routes, vec![]);
        seen.openings = Some(vec![opening]);
        let mut out: Vec<String> = compare(&house(), &services, &[], &seen, NOW)
            .services
            .into_iter()
            .filter(|s| {
                s.findings
                    == [Finding::PublishedBeyond {
                        via: "firewall".into(),
                        name: "7".into(),
                        reach: Reach::Internet,
                    }]
            })
            .map(|s| s.service.id)
            .collect();
        out.sort();
        out
    };
    let player = route("player", "player.home.example.org");
    let routes = vec![player.clone(), wiki.clone()];
    assert_eq!(
        found(routes.clone(), forward("443", "192.0.2.30")),
        ["player", "wiki"]
    );
    assert_eq!(
        found(routes.clone(), forward("8443", "192.0.2.30:443")),
        ["player", "wiki"]
    );
    assert!(found(routes, forward("443", "192.0.2.31")).is_empty());

    // A proxy that says its port: another port of its machine is not it,
    // and a range that is not read is not taken for closed.
    let mut on_443 = player.clone();
    on_443.addresses = vec!["192.0.2.30:443".into()];
    let one = |opening| found(vec![on_443.clone()], opening);
    assert_eq!(one(forward("443", "192.0.2.30")), ["player"]);
    assert!(one(forward("22", "192.0.2.30")).is_empty());
    assert!(one(forward("443", "192.0.2.30:22")).is_empty());
    assert_eq!(one(forward("400-500", "192.0.2.30")), ["player"]);
    // A range sent to the ports from 400 on, and a port given by its name.
    assert_eq!(one(forward("400-500", "192.0.2.30:400")), ["player"]);
    assert_eq!(one(forward("8443", "192.0.2.30:https")), ["player"]);

    // Two IPv6 addresses of one network are two addresses.
    let mut six = player.clone();
    six.addresses = vec!["2001:db8::30".into()];
    assert_eq!(
        found(vec![six.clone()], forward("443", "2001:db8::30")),
        ["player"]
    );
    assert!(found(vec![six], forward("443", "2001:db8::31")).is_empty());

    // The proxy lets only the house in, and sees who asks.
    let mut fenced = player;
    fenced.allow_list = vec![Network::parse("192.0.2.0/24").unwrap()];
    fenced.client_address = Some(true);
    assert!(found(vec![fenced.clone()], forward("443", "192.0.2.30")).is_empty());
    fenced.client_address = Some(false);
    assert_eq!(
        found(vec![fenced], forward("443", "192.0.2.30")),
        ["player"]
    );
}

#[test]
fn a_route_kept_without_backends_still_reads() {
    let mut value = serde_json::to_value(route("wiki", "wiki.example.org")).unwrap();
    value.as_object_mut().unwrap().remove("backends");
    let read: Route = serde_json::from_value(value).unwrap();
    assert!(read.backends.is_empty());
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
    // One that lasts days, with its renewal still ahead.
    assert_eq!(
        issued(Some(NOW + 3 * 86_400), Some(NOW + 86_400), None).state(NOW),
        IssuedState::Fine
    );
    assert_eq!(
        issued(Some(NOW + 86_400), Some(NOW - 7_200), None).state(NOW),
        IssuedState::RenewalLate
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

/// Every refusal, with the names it carries. The match is here so that a new
/// one does not compile until somebody comes and adds it to the list too.
fn refusals() -> Vec<(Refusal, Vec<&'static str>)> {
    let route = || "media/player".to_string();
    let object = || "Ingress media/player".to_string();
    let all = vec![
        Refusal::ClientAddressNotPreserved { route: route() },
        Refusal::ClientAddressNotKnown { route: route() },
        Refusal::NoHouseNetworks,
        Refusal::NoVpnNetworks,
        Refusal::NotFound,
        Refusal::Off,
        Refusal::ProxyNotSupported { route: route() },
        Refusal::SeveralSources {
            sources: vec!["cluster".into(), "edge".into()],
        },
        Refusal::WiderThanDeclared {
            declared: Reach::Vpn,
        },
        Refusal::NotOurs { object: object() },
        Refusal::Shared { object: object() },
        Refusal::HostNetwork {
            pod: "media/player-0".into(),
        },
        Refusal::RoutesNotKnown,
        Refusal::NoOwnAddress,
        Refusal::DeclarationsNotKnown,
    ];
    all.into_iter()
        .map(|refusal| {
            let names = match &refusal {
                Refusal::ClientAddressNotPreserved { .. }
                | Refusal::ClientAddressNotKnown { .. }
                | Refusal::ProxyNotSupported { .. } => vec!["media/player"],
                Refusal::SeveralSources { .. } => vec!["cluster", "edge"],
                Refusal::WiderThanDeclared { .. } => vec!["VPN"],
                Refusal::NotOurs { .. } | Refusal::Shared { .. } => vec!["Ingress media/player"],
                Refusal::HostNetwork { .. } => vec!["media/player-0"],
                Refusal::NoHouseNetworks
                | Refusal::NoVpnNetworks
                | Refusal::NotFound
                | Refusal::Off
                | Refusal::RoutesNotKnown
                | Refusal::NoOwnAddress
                | Refusal::DeclarationsNotKnown => vec![],
            };
            (refusal, names)
        })
        .collect()
}

#[test]
fn every_refusal_says_why_in_every_language_with_the_names_it_carries() {
    use crate::presentation::i18n::{I18n, Lang};
    let texts = I18n::load().unwrap();
    let all = refusals();
    let slugs: std::collections::BTreeSet<&str> = all.iter().map(|(r, _)| r.slug()).collect();
    assert_eq!(slugs.len(), all.len(), "each once");
    for lang in Lang::ALL {
        // A sentence without its refusal is one nobody can read.
        let written = texts
            .keys(lang)
            .iter()
            .filter(|key| key.starts_with("security.refusal."))
            .count();
        assert_eq!(written, all.len(), "{lang:?}");
        for (refusal, names) in &all {
            let slug = refusal.slug();
            assert!(
                texts.has(lang, &format!("security.refusal.{slug}")),
                "{lang:?} {slug}"
            );
            let said = refusal.sentence(&texts, lang);
            assert!(!said.contains(slug) || slug == "off", "{lang:?}: {said}");
            assert!(
                said.ends_with('.') && !said.contains('{'),
                "{lang:?}: {said}"
            );
            for name in names {
                assert!(said.contains(name), "{lang:?} {slug} lacks {name}: {said}");
            }
            // What programs read stays as it was.
            let sent = serde_json::to_value(refusal).unwrap();
            assert_eq!(sent["refusal"], slug);
        }
    }
}

#[test]
fn the_profile_is_signed_with_a_certificate_and_its_key_or_not_at_all() {
    let read = |keys: &str| crate::config::Config::from_toml(&format!("[exposure]\n{keys}"));
    let certificate = "profile_certificate = \"/etc/paapeos/profile.pem\"\n";
    let key = "profile_key = \"/etc/paapeos/profile.key\"\n";
    assert!(read("").unwrap().exposure.profile_key.is_none());
    assert!(read(&format!("{certificate}{key}")).is_ok());
    for (one, missing) in [(certificate, "profile_key"), (key, "profile_certificate")] {
        let error = read(one).unwrap_err().to_string();
        assert!(
            error.contains(&format!("needs exposure.{missing}")),
            "{error}"
        );
    }
}

/// A route of `host`, asking the forward authentication at each of `asks`.
fn signed(host: &str, asks: &[&str], tls: bool) -> Route {
    let mut route = route("r", host);
    route.tls = Some(tls);
    route.sign_in = Some(!asks.is_empty());
    if !asks.is_empty() {
        route.asks = vec![asks.iter().map(ToString::to_string).collect()];
    }
    route.sign_in_by = AskedAt::new(&[], Some("https://paapeos.example.org")).judge(&route);
    route
}

const HERE: &str = "https://paapeos.example.org/forward-auth";
const APP: &str = "wiki.example.org";

fn answered(url: &str, asks: Option<bool>) -> PageProbe {
    PageProbe {
        url: url.into(),
        answers: true,
        status: Some(200),
        plain_http: true,
        asks_sign_in: asks,
        admin: false,
        password_field: false,
        error: None,
    }
}

#[test]
fn a_route_asks_this_server_only_when_every_way_in_does() {
    let asked = AskedAt::new(&[], Some("https://paapeos.example.org"));
    let mut route = signed(APP, &[HERE], true);
    assert_eq!(asked.judge(&route), Some(SignInBy::ThisServer));
    route.asks.push(Vec::new());
    assert_eq!(asked.judge(&route), Some(SignInBy::Other));
    route.asks = vec![vec!["http://auth.example.org/verify".into()]];
    assert_eq!(asked.judge(&route), Some(SignInBy::Other));
    route.asks.clear();
    assert_eq!(asked.judge(&route), Some(SignInBy::Other));
    route.sign_in = None;
    assert_eq!(asked.judge(&route), None);
}

#[test]
fn an_application_requires_sign_in_when_every_route_asks_this_server() {
    let routes = [signed(APP, &[HERE], true), signed(APP, &[HERE], false)];
    let seen = sign_in_seen(APP, &routes, false, OwnAddress::None, false);
    assert_eq!(
        (seen.state, seen.address, seen.asked),
        (SignInState::Required, None, true)
    );
    let shut = answered("http://192.0.2.21", Some(true));
    let seen = sign_in_seen(APP, &routes, false, OwnAddress::Asked(&shut), false);
    assert_eq!(seen.state, SignInState::Required);
    let gone = PageProbe {
        answers: false,
        asks_sign_in: None,
        ..shut
    };
    let seen = sign_in_seen(APP, &routes, false, OwnAddress::Asked(&gone), false);
    assert_eq!(seen.state, SignInState::Required);
}

#[test]
fn a_route_that_asks_for_nothing_leaves_it_open_beside() {
    let routes = [signed(APP, &[HERE], true), signed(APP, &[], false)];
    let seen = sign_in_seen(APP, &routes, false, OwnAddress::None, false);
    assert_eq!(seen.state, SignInState::Beside);
    assert_eq!(seen.address.as_deref(), Some("http://wiki.example.org"));
    assert!(seen.by_route && seen.asked);
    // Also when another source could not be read: it was seen.
    let seen = sign_in_seen(APP, &routes, true, OwnAddress::None, false);
    assert_eq!(seen.state, SignInState::Beside);
}

#[test]
fn an_own_address_that_answers_without_asking_leaves_it_open_beside() {
    let routes = [signed(APP, &[HERE], true)];
    let open = answered("http://192.0.2.21:3000", Some(false));
    let seen = sign_in_seen(APP, &routes, false, OwnAddress::Asked(&open), false);
    assert_eq!(seen.state, SignInState::Beside);
    assert_eq!(seen.address.as_deref(), Some("http://192.0.2.21:3000"));
    assert!(!seen.by_route && seen.asked);
}

#[test]
fn nothing_is_required_that_was_not_seen() {
    let state = |routes: &[Route], unread, own| sign_in_seen(APP, routes, unread, own, false).state;
    let asks = signed(APP, &[HERE], true);
    // No proxy was read, or it has no route for the host.
    assert_eq!(state(&[], false, OwnAddress::None), SignInState::Unknown);
    let other = signed("notes.example.org", &[HERE], true);
    assert_eq!(
        state(&[other], false, OwnAddress::None),
        SignInState::Unknown
    );
    // Another sign-in, a tunnel's, or a plugin's.
    let elsewhere = signed(APP, &["http://auth.example.org/verify"], true);
    let both = [asks.clone(), elsewhere];
    assert_eq!(state(&both, false, OwnAddress::None), SignInState::Unknown);
    let mut unsure = signed(APP, &[], true);
    unsure.sign_in = None;
    let both = [asks.clone(), unsure];
    assert_eq!(state(&both, false, OwnAddress::None), SignInState::Unknown);
    // A source of routes that did not answer.
    let one = [asks.clone()];
    assert_eq!(state(&one, true, OwnAddress::None), SignInState::Unknown);
    // An own address that was not asked, or told nothing.
    assert_eq!(
        state(&one, false, OwnAddress::NotAsked),
        SignInState::Unknown
    );
    let silent = answered("http://192.0.2.21", None);
    let own = OwnAddress::Asked(&silent);
    assert_eq!(state(&one, false, own), SignInState::Unknown);
}

#[test]
fn a_wider_route_that_may_take_the_host_is_counted() {
    let asks = signed(APP, &[HERE], true);
    let state = |wider: Route| {
        sign_in_seen(APP, &[asks.clone(), wider], false, OwnAddress::None, false).state
    };
    let wild = signed("*.example.org", &[], true);
    assert_eq!(state(wild), SignInState::Unknown);
    let mut paths = signed("other.example.net", &[], true);
    paths.hosts.clear();
    paths.may_take = vec![APP.into()];
    assert_eq!(state(paths), SignInState::Unknown);
    let wild = signed("*.example.org", &[HERE], true);
    assert_eq!(state(wild.clone()), SignInState::Required);
    // With no route of its own, the pattern is what serves it.
    let seen = sign_in_seen(APP, &[wild], false, OwnAddress::None, false);
    assert_eq!(seen.state, SignInState::Required);
}

/// An address that nothing on the network reaches opens nothing on it: it is
/// said apart, and what the routes say decides.
#[test]
fn an_address_of_the_cluster_alone_is_not_open_on_the_network() {
    let asks = [signed(APP, &[HERE], true)];
    let url = "http://wiki.docs.svc:3000";
    let open = answered(url, Some(false));
    let own = |probe, alone| OwnAddress::InCluster { url, probe, alone };
    let told = |alone| {
        let address = url.to_string();
        Some(InCluster { address, alone })
    };
    let seen = sign_in_seen(APP, &asks, false, own(Some(&open), true), false);
    assert_eq!(
        (seen.state, seen.address, seen.inside),
        (SignInState::Required, None, told(true))
    );
    // One that asks for a sign-in of its own is no way in, but for an
    // application that trusts the name it is sent.
    let shut = answered(url, Some(true));
    for (trusts, inside) in [(false, None), (true, told(true))] {
        let seen = sign_in_seen(APP, &asks, false, own(Some(&shut), true), trusts);
        assert_eq!(seen.state, SignInState::Required);
        assert_eq!(seen.inside, inside);
    }
    let seen = sign_in_seen(APP, &asks, false, own(None, true), true);
    assert_eq!((seen.state, seen.inside), (SignInState::Required, None));
    // A route that asks for nothing is still open on the network, and a
    // source that was not read is still not known.
    let routes = [signed(APP, &[], true)];
    let seen = sign_in_seen(APP, &routes, false, own(Some(&open), true), false);
    assert_eq!(seen.state, SignInState::Beside);
    assert_eq!(seen.address.as_deref(), Some("https://wiki.example.org"));
    assert_eq!(seen.inside, told(true));
    let seen = sign_in_seen(APP, &asks, true, own(Some(&open), true), false);
    assert_eq!(seen.state, SignInState::Unknown);
}

/// What the cluster does not say of its own address is not known: it is never
/// "sign-in required" on the word of the routes alone.
#[test]
fn an_address_of_a_cluster_that_could_not_be_judged_is_never_required() {
    let asks = [signed(APP, &[HERE], true)];
    let url = "http://wiki.docs.svc:3000";
    let (open, shut) = (answered(url, Some(false)), answered(url, Some(true)));
    let silent = PageProbe {
        answers: false,
        ..answered(url, None)
    };
    for (probe, trusts, state, told) in [
        (Some(&open), false, SignInState::Unknown, true),
        // It did not answer this server, or was not asked: nobody knows whom
        // it answers.
        (Some(&silent), false, SignInState::Unknown, false),
        (None, false, SignInState::Unknown, false),
        (Some(&shut), false, SignInState::Required, false),
        (Some(&shut), true, SignInState::Unknown, true),
    ] {
        let alone = false;
        let own = OwnAddress::InCluster { url, probe, alone };
        let seen = sign_in_seen(APP, &asks, false, own, trusts);
        assert_eq!(seen.state, state, "{probe:?} {trusts}");
        assert_eq!(seen.address, None);
        let address = url.to_string();
        assert_eq!(seen.inside, told.then_some(InCluster { address, alone }));
    }
}

/// The address is the cluster's alone, and a proxy leads to it by another
/// host: whoever asks there is on the network.
#[test]
fn another_host_that_leads_to_the_address_of_a_cluster_opens_it() {
    let url = "http://wiki.docs.svc:3000";
    let open = answered(url, Some(false));
    let seen = |sign_in: Option<bool>, asks: &[&str], to: &str| {
        let mut other = signed("old.example.org", asks, true);
        other.sign_in = sign_in;
        if sign_in.is_none() {
            other.sign_in_by = None;
        }
        other.backends = vec![to.into()];
        let routes = [signed(APP, &[HERE], true), other];
        let (probe, alone) = (Some(&open), true);
        let own = OwnAddress::InCluster { url, probe, alone };
        sign_in_seen(APP, &routes, false, own, false)
    };
    let here = "wiki.docs.svc:3000";
    let beside = seen(Some(false), &[], here);
    assert_eq!(beside.state, SignInState::Beside);
    assert_eq!(beside.address.as_deref(), Some("https://old.example.org"));
    assert_eq!(beside.inside, None);
    let unsure = seen(None, &[], here);
    assert_eq!(unsure.state, SignInState::Unknown);
    assert!(!unsure.inside.unwrap().alone);
    // One that asks this server, or leads to another program, opens nothing.
    for fine in [
        seen(Some(true), &[HERE], here),
        seen(Some(false), &[], "wiki.docs.svc:3001"),
    ] {
        assert_eq!(fine.state, SignInState::Required);
        assert!(fine.inside.unwrap().alone);
    }
}

#[test]
fn an_application_that_trusts_the_name_is_open_at_any_address_that_answers() {
    let routes = [signed(APP, &[HERE], true)];
    for asks in [Some(true), None] {
        let own = answered("http://192.0.2.21:3000", asks);
        let seen = sign_in_seen(APP, &routes, false, OwnAddress::Asked(&own), true);
        assert_eq!(seen.state, SignInState::Beside);
        assert_eq!(seen.address.as_deref(), Some("http://192.0.2.21:3000"));
        assert!(seen.direct);
    }
    let shut = PageProbe {
        answers: false,
        asks_sign_in: None,
        ..answered("http://192.0.2.21:3000", None)
    };
    let seen = sign_in_seen(APP, &routes, false, OwnAddress::Asked(&shut), true);
    assert_eq!(seen.state, SignInState::Required);
}
