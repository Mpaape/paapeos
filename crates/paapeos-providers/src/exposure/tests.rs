//! What clients do with an authority's name constraints, checked with
//! `rcgen` (to build authorities) and `rustls` (the client), and how what
//! an address serves is judged.

use super::served::judge;
use super::x509::{authority, authority_of, describe, holds_private_key};
use paapeos_core::exposure::certs::{judge as judge_constraints, Constraint, ServedState};
use paapeos_core::exposure::{House, Network};
use rcgen::{
    BasicConstraints, CertificateParams, CertifiedIssuer, CidrSubnet, DnType, GeneralSubtree, IsCa,
    Issuer, KeyPair, NameConstraints,
};
use rustls::pki_types::UnixTime;
use std::time::Duration;

fn house() -> House {
    House {
        domains: vec!["home.example.org".into()],
        networks: vec![Network::parse("192.0.2.0/24").unwrap()],
    }
}

pub(super) fn authority_params(constraints: Option<NameConstraints>) -> CertificateParams {
    let mut params = CertificateParams::new(Vec::<String>::new()).unwrap();
    params
        .distinguished_name
        .push(DnType::CommonName, "House authority");
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    params.name_constraints = constraints;
    params
}

fn house_constraints() -> NameConstraints {
    NameConstraints {
        permitted_subtrees: vec![
            GeneralSubtree::DnsName("home.example.org".into()),
            GeneralSubtree::IpAddress(CidrSubnet::from_v4_prefix([192, 0, 2, 0], 24)),
        ],
        excluded_subtrees: vec![GeneralSubtree::IpAddress(CidrSubnet::from_v6_prefix(
            [0; 16], 0,
        ))],
    }
}

fn leaf(names: &[&str], issuer: &Issuer<'_, KeyPair>) -> Vec<u8> {
    let params =
        CertificateParams::new(names.iter().map(|n| (*n).to_string()).collect::<Vec<_>>()).unwrap();
    let key = KeyPair::generate().unwrap();
    params.signed_by(&key, issuer).unwrap().der().to_vec()
}

fn roots(der: &[u8]) -> rustls::RootCertStore {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(der.to_vec().into()).unwrap();
    roots
}

fn now() -> UnixTime {
    UnixTime::since_unix_epoch(Duration::from_secs(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs(),
    ))
}

#[test]
fn a_constrained_authority_is_read_and_judged_limited() {
    let ca = CertifiedIssuer::self_signed(
        authority_params(Some(house_constraints())),
        KeyPair::generate().unwrap(),
    )
    .unwrap();
    let read = authority_of(ca.der()).unwrap();
    let constraints = read.constraints.clone().unwrap();
    assert!(constraints.critical);
    assert_eq!(constraints.permitted_names, ["home.example.org"]);
    assert_eq!(
        constraints.permitted_networks,
        [Network::parse("192.0.2.0/24").unwrap()]
    );
    assert_eq!(
        constraints.excluded_networks,
        [Network::parse("::/0").unwrap()]
    );
    assert_eq!(
        judge_constraints(read.constraints.as_ref(), &house()),
        Constraint::Limited
    );
    assert!(read.subject.contains("House authority"));
    assert!(read.pem.starts_with("-----BEGIN CERTIFICATE-----"));
}

#[test]
fn rustls_refuses_what_a_constrained_authority_issues_outside_the_house() {
    let ca = CertifiedIssuer::self_signed(
        authority_params(Some(house_constraints())),
        KeyPair::generate().unwrap(),
    )
    .unwrap();
    let inside = leaf(&["nas.home.example.org"], &ca);
    let (state, _) = judge(roots(ca.der()), &inside, &[], "nas.home.example.org", now());
    assert_eq!(state, ServedState::Valid);
    let address = leaf(&["192.0.2.10"], &ca);
    let (state, _) = judge(roots(ca.der()), &address, &[], "192.0.2.10", now());
    assert_eq!(state, ServedState::Valid);

    // A bank's name, issued by the house's authority: refused.
    let bank = leaf(&["bank.example.net"], &ca);
    let (state, detail) = judge(roots(ca.der()), &bank, &[], "bank.example.net", now());
    assert_ne!(state, ServedState::Valid, "{detail:?}");
    // An address outside the house: refused.
    let outside = leaf(&["203.0.113.9"], &ca);
    let (state, _) = judge(roots(ca.der()), &outside, &[], "203.0.113.9", now());
    assert_ne!(state, ServedState::Valid);
    // A name that only ends like the house's: refused.
    let lookalike = leaf(&["evilhome.example.org"], &ca);
    let (state, _) = judge(
        roots(ca.der()),
        &lookalike,
        &[],
        "evilhome.example.org",
        now(),
    );
    assert_ne!(state, ServedState::Valid);
}

#[test]
fn an_authority_without_constraints_speaks_for_anyone() {
    let ca =
        CertifiedIssuer::self_signed(authority_params(None), KeyPair::generate().unwrap()).unwrap();
    let read = authority_of(ca.der()).unwrap();
    assert_eq!(
        judge_constraints(read.constraints.as_ref(), &house()),
        Constraint::Missing
    );
    // Which is why it matters: a client accepts its certificate for a bank.
    let bank = leaf(&["bank.example.net"], &ca);
    let (state, _) = judge(roots(ca.der()), &bank, &[], "bank.example.net", now());
    assert_eq!(state, ServedState::Valid);
}

#[test]
fn reissuing_with_the_same_key_keeps_what_it_issued_valid() {
    // The authority as it is: no constraints.
    let key = KeyPair::generate().unwrap();
    let pem_key = key.serialize_pem();
    let old = CertifiedIssuer::self_signed(authority_params(None), key).unwrap();
    let issued = leaf(&["nas.home.example.org"], &old);
    // Reissued with the same subject and key, now constrained.
    let same_key = KeyPair::from_pem(&pem_key).unwrap();
    let new = CertifiedIssuer::self_signed(authority_params(Some(house_constraints())), same_key)
        .unwrap();
    assert_eq!(
        describe(old.der()).unwrap().subject,
        describe(new.der()).unwrap().subject
    );
    // What the old one issued is accepted by a device that trusts the new
    // one, and by one that still trusts the old one.
    for trusted in [new.der().to_vec(), old.der().to_vec()] {
        let (state, detail) = judge(roots(&trusted), &issued, &[], "nas.home.example.org", now());
        assert_eq!(state, ServedState::Valid, "{detail:?}");
    }
    // And the new one holds: it no longer speaks for a bank.
    let bank = leaf(&["bank.example.net"], &old);
    let (state, _) = judge(roots(new.der()), &bank, &[], "bank.example.net", now());
    assert_ne!(state, ServedState::Valid);
}

#[test]
fn what_an_address_serves_is_named() {
    let ca =
        CertifiedIssuer::self_signed(authority_params(None), KeyPair::generate().unwrap()).unwrap();
    let issued = leaf(&["nas.home.example.org"], &ca);
    let (state, _) = judge(
        roots(ca.der()),
        &issued,
        &[],
        "wiki.home.example.org",
        now(),
    );
    assert_eq!(state, ServedState::WrongName);
    let (state, _) = judge(
        rustls::RootCertStore::empty(),
        &issued,
        &[],
        "nas.home.example.org",
        now(),
    );
    assert_eq!(state, ServedState::UnknownAuthority);
    let later = UnixTime::since_unix_epoch(Duration::from_secs(80_000_000_000));
    let (state, _) = judge(roots(ca.der()), &issued, &[], "nas.home.example.org", later);
    assert_eq!(state, ServedState::Expired);

    let mut params = CertificateParams::new(vec!["nas.home.example.org".to_string()]).unwrap();
    params
        .distinguished_name
        .push(DnType::CommonName, "TRAEFIK DEFAULT CERT");
    let placeholder = params.self_signed(&KeyPair::generate().unwrap()).unwrap();
    let (state, _) = judge(
        rustls::RootCertStore::empty(),
        placeholder.der(),
        &[],
        "nas.home.example.org",
        now(),
    );
    assert_eq!(state, ServedState::SelfSignedDefault);
    params.distinguished_name = rcgen::DistinguishedName::new();
    params
        .distinguished_name
        .push(DnType::CommonName, "nas.home.example.org");
    let own = params.self_signed(&KeyPair::generate().unwrap()).unwrap();
    let (state, _) = judge(
        rustls::RootCertStore::empty(),
        own.der(),
        &[],
        "nas.home.example.org",
        now(),
    );
    assert_eq!(state, ServedState::SelfSigned);
}

#[test]
fn a_file_with_a_private_key_is_refused_and_not_read() {
    let key = KeyPair::generate().unwrap();
    let ca = CertifiedIssuer::self_signed(authority_params(None), key).unwrap();
    let both = format!(
        "{}{}",
        ca.pem(),
        KeyPair::generate().unwrap().serialize_pem()
    );
    assert!(holds_private_key(both.as_bytes()));
    let refused = authority(both.as_bytes()).unwrap_err();
    assert!(refused.contains("private key"));
    assert!(!refused.contains("BEGIN"), "the key is never echoed");
    assert!(authority(ca.pem().as_bytes()).is_ok());
    assert!(authority(b"nothing").is_err());
}

#[tokio::test]
async fn a_live_address_is_read_with_the_house_authority() {
    use paapeos_core::exposure::certs::ServedCheck;
    let ca = CertifiedIssuer::self_signed(
        authority_params(Some(house_constraints())),
        KeyPair::generate().unwrap(),
    )
    .unwrap();
    let leaf_key = KeyPair::generate().unwrap();
    let leaf_params = CertificateParams::new(vec!["localhost".to_string()]).unwrap();
    let leaf_cert = leaf_params.signed_by(&leaf_key, &ca).unwrap();
    #[allow(deprecated)]
    let config = rustls::ServerConfig::builder_with_provider(std::sync::Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(
        vec![leaf_cert.der().clone()],
        rustls::pki_types::PrivateKeyDer::try_from(leaf_key.serialize_der()).unwrap(),
    )
    .unwrap();
    let acceptor = tokio_rustls::TlsAcceptor::from(std::sync::Arc::new(config));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let _ = acceptor.accept(stream).await;
        }
    });
    let watch = super::served::Watch::new(&crate::http::HttpSettings::default());
    let address = format!("https://localhost:{port}/");
    // `localhost` is outside the house's constraints: refused even with
    // the authority trusted.
    let house = authority_of(ca.der()).unwrap();
    let served = watch.check(&address, std::slice::from_ref(&house)).await;
    assert_ne!(served.state, ServedState::Valid, "{served:?}");
    assert_eq!(served.names, ["localhost"]);
    // Without the authority: unknown.
    let served = watch.check(&address, &[]).await;
    assert_eq!(served.state, ServedState::UnknownAuthority, "{served:?}");
    assert_eq!(
        watch.check("http://192.0.2.1/", &[]).await.state,
        ServedState::NoTls
    );
}

mod reading {
    use crate::exposure::cluster::{parse_published, runs_in, ALLOW_LIST, PROXY_PROTOCOL};
    use crate::exposure::issuers::{
        parse_certificates, parse_issuers, read_certificate_file, AuthoritySource, CertificateFiles,
    };
    use crate::exposure::probe::read_page;
    use paapeos_core::exposure::certs::{CertificateIssuer, Challenge, IssuerKind};
    use paapeos_core::exposure::reach::RouteKind;
    use paapeos_core::exposure::within::Within;
    use serde_json::json;

    fn ingress(name: &str, class: &str, annotations: serde_json::Value) -> serde_json::Value {
        json!({
            "metadata": {"namespace": "media", "name": name, "annotations": annotations},
            "spec": {"ingressClassName": class, "rules": [{"host": format!("{name}.home.example.org"),
                "http": {"paths": [{"backend": {"service": {"name": name}}}]}}]},
            "status": {"loadBalancer": {"ingress": [{"ip": "192.0.2.30"}]}}
        })
    }

    fn controller(policy: &str, annotations: serde_json::Value) -> serde_json::Value {
        json!({
            "metadata": {"namespace": "ingress", "name": "controller", "annotations": annotations},
            "spec": {"type": "LoadBalancer", "externalTrafficPolicy": policy,
                "ports": [{"port": 443, "protocol": "TCP"}]},
            "status": {"loadBalancer": {"ingress": [{"ip": "192.0.2.30"}]}}
        })
    }

    #[test]
    fn ingresses_become_routes_with_what_is_in_front() {
        let ingresses = [
            ingress("player", "nginx", json!({ALLOW_LIST: "192.0.2.0/24"})),
            ingress(
                "wiki",
                "nginx",
                json!({"nginx.ingress.kubernetes.io/auth-url": "http://auth"}),
            ),
            ingress("share", "cloudflare-tunnel", json!({})),
        ];
        let services = [
            controller("Cluster", json!({})),
            json!({"metadata": {"namespace": "tools", "name": "router"},
                "spec": {"type": "NodePort", "ports": [{"port": 8080}]}}),
        ];
        let published = parse_published(&ingresses, &services);
        let names: Vec<&str> = published.routes.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["media/player", "media/share", "media/wiki"]);
        let player = &published.routes[0];
        assert_eq!(player.allow_list.len(), 1);
        assert_eq!(player.client_address, Some(false));
        assert_eq!(player.sign_in, Some(false));
        assert_eq!(published.routes[1].kind, RouteKind::Tunnel);
        assert_eq!(published.routes[2].sign_in, Some(true));
        // The controller is not a listener of its own; the node port is.
        assert_eq!(published.listeners.len(), 1);
        assert_eq!(published.listeners[0].name, "tools/router");
        assert_eq!(published.listeners[0].ports, ["8080/TCP"]);

        let local = parse_published(&ingresses, &[controller("Local", json!({}))]);
        assert_eq!(local.routes[0].client_address, Some(true));
        let proxied = parse_published(
            &ingresses,
            &[controller("Cluster", json!({PROXY_PROTOCOL: "true"}))],
        );
        assert_eq!(proxied.routes[0].client_address, Some(true));
        let alone = parse_published(&ingresses, &[]);
        assert_eq!(alone.routes[0].client_address, None);
    }

    #[test]
    fn an_ingress_of_some_paths_says_that_its_host_alone_leads_nowhere() {
        let of = |paths: &[&str]| {
            let mut wiki = ingress("wiki", "nginx", json!({}));
            let backend = json!({"service": {"name": "wiki"}});
            let paths = paths
                .iter()
                .map(|path| json!({"path": path, "backend": backend}));
            wiki["spec"]["rules"][0]["http"]["paths"] = paths.collect();
            parse_published(&[wiki], &[]).routes[0].partial
        };
        assert!(of(&["/wiki", "/api(/|$)(.*)"]));
        assert!(!of(&["/api", "/"]) && !of(&[]));
    }

    #[test]
    fn an_ingress_says_where_it_sends() {
        let sends = |port: serde_json::Value, services: &[serde_json::Value]| {
            let mut wiki = ingress("wiki", "nginx", json!({}));
            wiki["spec"]["rules"][0]["http"]["paths"][0]["backend"]["service"]["port"] = port;
            parse_published(&[wiki], services).routes[0]
                .backends
                .clone()
        };
        let service = json!({"metadata": {"namespace": "media", "name": "wiki"},
            "spec": {"type": "LoadBalancer", "clusterIP": "198.51.100.7",
                "ports": [{"name": "web", "port": 3000}]},
            "status": {"loadBalancer": {"ingress": [{"ip": "192.0.2.41"}, {"ip": "2001:db8::41"}]}}});
        let all = [
            "192.0.2.41:3000",
            "198.51.100.7:3000",
            "[2001:db8::41]:3000",
            "wiki.media.svc.cluster.local:3000",
            "wiki.media.svc:3000",
            "wiki.media:3000",
        ];
        let services = [service];
        assert_eq!(sends(json!({"number": 3000}), &services), all);
        assert_eq!(sends(json!({"name": "web"}), &services), all);
        // A port nobody names is not guessed.
        assert!(sends(json!({"name": "web"}), &[]).is_empty());
        assert!(sends(json!(null), &services).is_empty());
    }

    /// A service of the cluster at the port 3000, which leads to the port of the
    /// pods that is called `http`.
    fn of_cluster(name: &str, address: &str, spec: serde_json::Value) -> serde_json::Value {
        let mut own = json!({
            "clusterIP": address, "clusterIPs": [address], "selector": {"app": "wiki"},
            "ports": [{"port": 3000, "targetPort": "http"}],
        });
        for (key, value) in spec.as_object().unwrap() {
            own[key] = value.clone();
        }
        json!({"metadata": {"namespace": "media", "name": name}, "spec": own})
    }

    #[test]
    fn the_addresses_of_the_cluster_alone_are_told_from_the_others() {
        let both = json!({"clusterIPs": ["198.51.100.7", "2001:db8::7"]});
        let mut published = parse_published(
            &[],
            &[
                of_cluster("wiki", "198.51.100.7", both),
                of_cluster("pods", "None", json!({"selector": {"app": "pods"}})),
            ],
        );
        published.cluster[0].ours = true;
        for (url, within) in [
            ("http://198.51.100.7:3000", Within::Inside),
            ("http://[2001:db8::7]:3000/", Within::Inside),
            ("http://wiki.media.svc:3000", Within::Inside),
            // Each program of a service without an address, at any port.
            ("http://pods.media.svc:8080", Within::NotKnown),
            ("http://198.51.100.8:3000", Within::NotACluster),
        ] {
            assert_eq!(published.within(url, true), within, "{url}");
        }
    }

    /// The name is the cluster's, and the same pods answer on the network.
    #[test]
    fn a_service_that_the_network_reaches_too_is_not_inside_alone() {
        let url = "http://wiki.media.svc:3000";
        let within = |own: serde_json::Value, others: &[serde_json::Value]| {
            let mut services = vec![of_cluster("wiki", "198.51.100.7", own)];
            services.extend_from_slice(others);
            parse_published(&[], &services).within(url, false)
        };
        for own in [
            json!({"type": "LoadBalancer"}),
            json!({"type": "NodePort"}),
            json!({"externalIPs": ["192.0.2.41"]}),
        ] {
            assert_eq!(within(own.clone(), &[]), Within::Network, "{own}");
        }
        // Where these lead is written elsewhere, perhaps on the network.
        for own in [
            json!({"type": "ExternalName", "externalName": "nas.home.example.org"}),
            json!({"selector": null}),
            json!({"selector": {}}),
        ] {
            assert_eq!(within(own.clone(), &[]), Within::NotKnown, "{own}");
        }
        // Another service gives the same pods an address on the network: at
        // this port, at one that is told in another way, or at another one.
        let balancer = |labels: serde_json::Value, to: serde_json::Value| {
            let spec = json!({
                "type": "LoadBalancer", "selector": labels,
                "ports": [{"port": 80, "targetPort": to}],
            });
            [of_cluster("wiki-out", "198.51.100.9", spec)]
        };
        for (labels, to, wanted) in [
            (json!({"app": "wiki"}), json!("http"), Within::Network),
            (
                json!({"app": "wiki", "tier": "web"}),
                json!("http"),
                Within::Network,
            ),
            (json!({"app": "wiki"}), json!(3000), Within::NotKnown),
            (json!({"app": "wiki"}), json!("feed"), Within::Inside),
            (json!({"app": "notes"}), json!("http"), Within::Inside),
        ] {
            let found = within(json!({}), &balancer(labels.clone(), to.clone()));
            assert_eq!(found, wanted, "{labels} {to}");
        }
        let mut elsewhere = balancer(json!({"app": "wiki"}), json!("http"));
        elsewhere[0]["metadata"]["namespace"] = json!("other");
        assert_eq!(within(json!({}), &elsewhere), Within::Inside);
    }

    #[test]
    fn a_program_knows_the_cluster_it_runs_in() {
        let mut api = of_cluster("kubernetes", "198.51.100.1", json!({"selector": null}));
        api["metadata"]["namespace"] = json!("default");
        let published = parse_published(&[], &[api]);
        for (told, ours) in [
            (Some("198.51.100.1"), true),
            (Some("198.51.100.2"), false),
            (Some("not an address"), false),
            (None, false),
        ] {
            assert_eq!(runs_in(&published.cluster, told), ours, "{told:?}");
        }
    }

    #[test]
    fn cert_manager_issuers_and_certificates_are_read() {
        let issuers = parse_issuers(&[
            json!({"metadata": {"name": "house"}, "spec": {"ca": {"secretName": "house-ca"}},
                "status": {"conditions": [{"type": "Ready", "status": "True"}]}}),
            json!({"metadata": {"name": "public"}, "spec": {"acme": {
                "server": "https://acme.example.org/directory",
                "solvers": [{"dns01": {}}]}}}),
            json!({"metadata": {"name": "test", "namespace": "lab"}, "spec": {"acme": {
                "server": "https://acme-staging.example.org/directory",
                "solvers": [{"http01": {}}]}}}),
        ]);
        assert_eq!(issuers[0].kind, IssuerKind::Internal);
        assert_eq!(issuers[0].ready, Some(true));
        assert_eq!(issuers[1].name, "lab/test");
        assert!(issuers[1].acme.as_ref().unwrap().staging);
        assert_eq!(issuers[2].acme.as_ref().unwrap().challenge, Challenge::Dns);
        let issued = parse_certificates(&[json!({
            "metadata": {"name": "wiki", "namespace": "docs"},
            "spec": {"dnsNames": ["wiki.home.example.org"], "ipAddresses": ["192.0.2.31"],
                "issuerRef": {"name": "house"}},
            "status": {"notAfter": "2027-01-01T00:00:00Z", "renewalTime": "2026-12-01T00:00:00Z",
                "conditions": [{"type": "Ready", "status": "False"}]}
        })]);
        assert_eq!(issued[0].hosts, ["wiki.home.example.org", "192.0.2.31"]);
        assert_eq!(issued[0].not_after, Some(1_798_761_600));
        assert_eq!(issued[0].ready, Some(false));
        assert!(AuthoritySource::config_map("trust/house-bundle/ca.crt").is_some());
        assert!(AuthoritySource::config_map("trust/../x").is_none());
    }

    #[tokio::test]
    async fn the_files_adapter_reads_certificates_and_skips_keys() {
        let dir = tempfile::TempDir::with_prefix("paapeos-files-").unwrap();
        let dir = dir.path().join("d");
        std::fs::create_dir_all(dir.join("issued")).unwrap();
        let key = rcgen::KeyPair::generate().unwrap();
        let ca = rcgen::CertifiedIssuer::self_signed(super::authority_params(None), key).unwrap();
        std::fs::write(dir.join("ca.pem"), ca.pem()).unwrap();
        let leaf = rcgen::CertificateParams::new(vec!["nas.home.example.org".to_string()])
            .unwrap()
            .signed_by(&rcgen::KeyPair::generate().unwrap(), &ca)
            .unwrap();
        std::fs::write(dir.join("issued/nas.pem"), leaf.pem()).unwrap();
        let secret = rcgen::KeyPair::generate().unwrap().serialize_pem();
        std::fs::write(dir.join("issued/nas-key.pem"), &secret).unwrap();
        let files = CertificateFiles::new("house", dir.join("ca.pem"), Some(dir.join("issued")));
        let view = files.view().await.unwrap();
        assert!(view.issuers[0].authority.is_some());
        assert_eq!(view.issued.len(), 1);
        assert_eq!(view.issued[0].hosts, ["nas.home.example.org"]);
        let shown = serde_json::to_string(&view).unwrap();
        assert!(!shown.contains("PRIVATE"));
        // An authority file with its key is refused.
        std::fs::write(dir.join("both.pem"), format!("{}{secret}", ca.pem())).unwrap();
        let refused = CertificateFiles::new("house", dir.join("both.pem"), None);
        let view = refused.view().await.unwrap();
        assert!(view.issuers[0].authority.is_none());
        assert!(view.issuers[0]
            .authority_error
            .as_deref()
            .unwrap()
            .contains("private key"));
        assert!(read_certificate_file(&dir.join("issued/nas-key.pem")).is_err());
    }

    #[test]
    fn a_page_says_whether_it_asks_for_sign_in() {
        let open = read_page(
            "http://192.0.2.40/admin",
            200,
            None,
            "<title>Router</title>",
        );
        assert_eq!(open.asks_sign_in, Some(false));
        assert!(open.admin && open.plain_http);
        let form = read_page(
            "http://192.0.2.40/",
            200,
            None,
            "<TITLE>Dashboard</TITLE><input type=\"password\">",
        );
        assert_eq!(form.asks_sign_in, Some(true));
        assert!(form.password_field && form.admin);
        let redirect = read_page(
            "https://wiki.home.example.org/",
            302,
            Some("/login?next=/"),
            "",
        );
        assert_eq!(redirect.asks_sign_in, Some(true));
        assert_eq!(
            read_page("https://x.example.org/", 401, None, "").asks_sign_in,
            Some(true)
        );
        assert_eq!(
            read_page("https://x.example.org/", 500, None, "").asks_sign_in,
            None
        );
    }
}
