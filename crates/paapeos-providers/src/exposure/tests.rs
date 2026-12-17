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

fn authority_params(constraints: Option<NameConstraints>) -> CertificateParams {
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
