//! A real TLS server whose certificate a household's own authority signed:
//! reached with the authority the person installed, refused without it, and
//! what the page then says.

use paapeos_android::authorities::{bundle, trusting};
use paapeos_android::bridge::Bridge;
use paapeos_android::page::Problem;
use paapeos_client::{Client, ClientError, Url};
use rcgen::{BasicConstraints, CertificateParams, CertifiedIssuer, DnType, IsCa, KeyPair};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

type Authority = CertifiedIssuer<'static, KeyPair>;

/// An authority with a new key, always of the same name.
fn authority() -> Authority {
    let mut params = CertificateParams::default();
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    params
        .distinguished_name
        .push(DnType::CommonName, "Example House");
    CertifiedIssuer::self_signed(params, KeyPair::generate().unwrap()).unwrap()
}

/// What the phone gives of `authority`, installed by the person.
fn installed(authority: &Authority) -> Option<Vec<u8>> {
    bundle(["user:0a1b2c3d.0".to_owned()], |_| {
        Some(authority.der().to_vec())
    })
}

/// A server in open mode with a certificate for `name` signed by
/// `authority`, good until the start of the year `until`.
async fn serve(authority: &Authority, name: &str, until: i32) -> String {
    let key = KeyPair::generate().unwrap();
    let mut params = CertificateParams::new(vec![name.to_owned()]).unwrap();
    params.not_before = rcgen::date_time_ymd(2001, 1, 1);
    params.not_after = rcgen::date_time_ymd(until, 1, 1);
    let certificate = params.signed_by(&key, authority).unwrap();
    #[allow(deprecated)]
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(
        vec![certificate.der().clone()],
        rustls::pki_types::PrivateKeyDer::try_from(key.serialize_der()).unwrap(),
    )
    .unwrap();
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("https://{}/", listener.local_addr().unwrap());
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let acceptor = acceptor.clone();
            tokio::spawn(async move {
                let Ok(mut stream) = acceptor.accept(stream).await else {
                    return;
                };
                let mut asked = Vec::new();
                while !asked.windows(4).any(|end| end == b"\r\n\r\n") {
                    if stream.read_buf(&mut asked).await.unwrap_or(0) == 0 {
                        return;
                    }
                }
                let body = r#"{"mode":"open","signed_in":false,"role":"admin"}"#;
                let answer = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\n\
                     content-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(answer.as_bytes()).await;
                let _ = stream.shutdown().await;
            });
        }
    });
    address
}

/// Asks the server for its mode, trusting `authorities` too.
async fn ask(server: &str, authorities: Option<Vec<u8>>) -> Result<String, ClientError> {
    let config = trusting(server, authorities)?.system_proxy(false);
    Ok(Client::new(config)?.whoami().await?.mode)
}

#[tokio::test]
async fn the_installed_authority_and_no_other_reaches_the_server() {
    let house = authority();
    let server = serve(&house, "127.0.0.1", 2100).await;
    assert_eq!(ask(&server, installed(&house)).await.unwrap(), "open");

    // None installed, and one of the same name made with another key.
    for authorities in [None, installed(&authority())] {
        let error = ask(&server, authorities).await.unwrap_err();
        assert!(error.untrusted_authority(), "{error}");
        assert_eq!(
            Problem::client(&server, &error),
            Problem::Untrusted {
                url: server.clone()
            }
        );
    }
}

#[tokio::test]
async fn an_expired_certificate_or_one_for_another_name_is_still_refused() {
    let house = authority();
    for server in [
        serve(&house, "127.0.0.1", 2002).await,
        serve(&house, "paapeos.example.org", 2100).await,
    ] {
        let error = ask(&server, installed(&house)).await.unwrap_err();
        // Installing an authority would not help: the page says the reason.
        let problem = Problem::client(&server, &error);
        assert!(
            matches!(&problem, Problem::Unreachable { reason, .. }
                if reason.contains("invalid peer certificate")),
            "{problem:?}"
        );
    }
}

#[tokio::test]
async fn the_shells_bridge_trusts_the_same_authorities() {
    let house = authority();
    let server = Url::parse(&serve(&house, "127.0.0.1", 2100).await).unwrap();
    for (authorities, expected) in [(installed(&house), 200), (None, 502)] {
        let bridge = Bridge::start(server.clone(), None, authorities, || {})
            .await
            .unwrap();
        let local = bridge.local();
        let answer = reqwest::Client::builder()
            .no_proxy()
            .resolve(
                local.host_str().unwrap(),
                ([127, 0, 0, 1], local.port().unwrap()).into(),
            )
            .build()
            .unwrap()
            .get(local.join("api/v1/whoami").unwrap())
            .send()
            .await
            .unwrap();
        assert_eq!(answer.status(), expected);
    }
}
