//! What an address really serves (ADR 33): the certificate is read from a
//! TLS handshake that stops once it is seen, so nothing is sent to the
//! service, then judged against the public roots, `[http] extra_ca_files`
//! and the house's internal authorities.

use super::x509::describe;
use crate::http::HttpSettings;
use paapeos_core::async_trait;
use paapeos_core::exposure::certs::{
    der_of, placeholder, Authority, Served, ServedCheck, ServedState,
};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::WebPkiServerVerifier;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{CertificateError, DigitallySignedStruct, SignatureScheme};
use std::sync::{Arc, Mutex};
use std::time::Duration;

type Chain = (Vec<u8>, Vec<Vec<u8>>);

/// Keeps the chain a server presents, then stops the handshake.
#[derive(Debug)]
struct Capture {
    provider: Arc<rustls::crypto::CryptoProvider>,
    seen: Mutex<Option<Chain>>,
}

impl ServerCertVerifier for Capture {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        if let Ok(mut seen) = self.seen.lock() {
            *seen = Some((
                end_entity.to_vec(),
                intermediates.iter().map(|c| c.to_vec()).collect(),
            ));
        }
        Err(rustls::Error::General("read, and stopped".into()))
    }

    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General("not reached".into()))
    }

    fn verify_tls13_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General("not reached".into()))
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// Checks addresses with the roots and the time limit of `[http]`.
pub struct Watch {
    roots: Result<rustls::RootCertStore, String>,
    limit: Duration,
}

impl Watch {
    /// A watch over `http`'s roots.
    #[must_use]
    pub fn new(http: &HttpSettings) -> Watch {
        Watch {
            roots: crate::comms::roots(http, None),
            limit: Duration::from_secs(http.timeout_seconds.max(1)),
        }
    }
}

// The provider the rest of the crate uses; its post-quantum successor is
// not needed to read a certificate.
#[allow(deprecated)]
fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

fn outcome(address: &str, state: ServedState, detail: Option<String>) -> Served {
    Served {
        address: address.to_string(),
        state,
        subject: None,
        issuer: None,
        names: Vec::new(),
        not_after: None,
        detail,
    }
}

/// The state of the chain `end_entity` and `intermediates` presented for
/// `host`, trusting `roots`, at `now`.
#[must_use]
pub fn judge(
    roots: rustls::RootCertStore,
    end_entity: &[u8],
    intermediates: &[Vec<u8>],
    host: &str,
    now: UnixTime,
) -> (ServedState, Option<String>) {
    let described = describe(end_entity).ok();
    let self_signed = || {
        let subject = described.as_ref().map_or("", |d| d.subject.as_str());
        if placeholder(subject) {
            ServedState::SelfSignedDefault
        } else {
            ServedState::SelfSigned
        }
    };
    let untrusted = || {
        if described.as_ref().is_some_and(|d| d.self_issued) {
            self_signed()
        } else {
            ServedState::UnknownAuthority
        }
    };
    if roots.is_empty() {
        return (untrusted(), Some("no authority is trusted".into()));
    }
    let verifier =
        match WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider()).build() {
            Ok(verifier) => verifier,
            Err(error) => return (ServedState::NotKnown, Some(error.to_string())),
        };
    let Ok(name) = ServerName::try_from(host.to_string()) else {
        return (ServedState::NotKnown, Some("not a host name".into()));
    };
    let intermediates: Vec<CertificateDer<'_>> = intermediates
        .iter()
        .map(|der| CertificateDer::from(der.as_slice()))
        .collect();
    let result = verifier.verify_server_cert(
        &CertificateDer::from(end_entity),
        &intermediates,
        &name,
        &[],
        now,
    );
    match result {
        Ok(_) => (ServedState::Valid, None),
        Err(rustls::Error::InvalidCertificate(error)) => {
            let detail = Some(format!("{error:?}"));
            let state = match error {
                CertificateError::Expired | CertificateError::ExpiredContext { .. } => {
                    ServedState::Expired
                }
                CertificateError::NotValidForName
                | CertificateError::NotValidForNameContext { .. } => ServedState::WrongName,
                _ => untrusted(),
            };
            (state, detail)
        }
        Err(error) => (ServedState::UnknownAuthority, Some(error.to_string())),
    }
}

#[async_trait]
impl ServedCheck for Watch {
    async fn check(&self, address: &str, authorities: &[Authority]) -> Served {
        let Ok(parsed) = url::Url::parse(address) else {
            return outcome(
                address,
                ServedState::NotKnown,
                Some("not an address".into()),
            );
        };
        if parsed.scheme() == "http" {
            return outcome(address, ServedState::NoTls, None);
        }
        if parsed.scheme() != "https" {
            return outcome(address, ServedState::NotKnown, Some("not https".into()));
        }
        let (Some(host), Some(port)) = (parsed.host_str(), parsed.port_or_known_default()) else {
            return outcome(address, ServedState::NotKnown, Some("no host".into()));
        };
        let host = host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .to_string();
        let mut roots = match &self.roots {
            Ok(roots) => roots.clone(),
            Err(error) => return outcome(address, ServedState::NotKnown, Some(error.clone())),
        };
        for authority in authorities {
            if let Some(der) = der_of(&authority.pem) {
                let _ = roots.add(CertificateDer::from(der));
            }
        }
        let capture = Arc::new(Capture {
            provider: provider(),
            seen: Mutex::new(None),
        });
        let config = match rustls::ClientConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()
        {
            Ok(builder) => builder
                .dangerous()
                .with_custom_certificate_verifier(capture.clone())
                .with_no_client_auth(),
            Err(error) => return outcome(address, ServedState::NotKnown, Some(error.to_string())),
        };
        let Ok(name) = ServerName::try_from(host.clone()) else {
            return outcome(
                address,
                ServedState::NotKnown,
                Some("not a host name".into()),
            );
        };
        let connector = tokio_rustls::TlsConnector::from(Arc::new(config));
        let handshake = async {
            let stream = tokio::net::TcpStream::connect((host.as_str(), port)).await?;
            connector.connect(name, stream).await.map(|_| ())
        };
        let finished = tokio::time::timeout(self.limit, handshake).await;
        let seen = capture.seen.lock().ok().and_then(|seen| seen.clone());
        let Some((end_entity, intermediates)) = seen else {
            let detail = match finished {
                Err(_) => "timed out".to_string(),
                Ok(Err(error)) => error.to_string(),
                Ok(Ok(())) => "no certificate".to_string(),
            };
            let state = if detail.contains("InvalidContentType") || detail.contains("corrupt") {
                ServedState::NoTls
            } else {
                ServedState::Unreachable
            };
            return outcome(address, state, Some(detail));
        };
        let (state, detail) = judge(roots, &end_entity, &intermediates, &host, UnixTime::now());
        let described = describe(&end_entity).ok();
        Served {
            address: address.to_string(),
            state,
            subject: described.as_ref().map(|d| d.subject.clone()),
            issuer: described.as_ref().map(|d| d.issuer.clone()),
            names: described
                .as_ref()
                .map(|d| d.names.clone())
                .unwrap_or_default(),
            not_after: described.and_then(|d| d.not_after),
            detail,
        }
    }
}
