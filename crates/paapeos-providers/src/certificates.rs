//! The certificates the settings screens watch (ADR 30): the one a service
//! presents, read from a TLS handshake that sends nothing else, and those
//! of the extra certificate authorities of `[http]`.

use crate::http::HttpSettings;
use paapeos_core::async_trait;
use paapeos_core::settings::{Certificate, CertificateWatch};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::WebPkiServerVerifier;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Reads certificates with the roots and the time limit of `[http]`.
pub struct Watch {
    roots: Result<Arc<rustls::RootCertStore>, String>,
    files: Vec<PathBuf>,
    limit: Duration,
}

impl Watch {
    /// A watch over `http`'s roots.
    #[must_use]
    pub fn new(http: &HttpSettings) -> Watch {
        Watch {
            roots: crate::comms::roots(http, None).map(Arc::new),
            files: http.extra_ca_files.clone(),
            limit: Duration::from_secs(http.timeout_seconds.max(1)),
        }
    }
}

/// Keeps the end-entity certificate and whether the usual checks accept
/// it, then stops the handshake: nothing is sent to the server.
#[derive(Debug)]
struct Recording {
    inner: Arc<WebPkiServerVerifier>,
    seen: Mutex<Option<(Vec<u8>, bool)>>,
}

impl ServerCertVerifier for Recording {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let trusted = self
            .inner
            .verify_server_cert(end_entity, intermediates, server_name, ocsp, now)
            .is_ok();
        if let Ok(mut seen) = self.seen.lock() {
            *seen = Some((end_entity.to_vec(), trusted));
        }
        Err(rustls::Error::General("read, and stopped".into()))
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.inner.supported_verify_schemes()
    }
}

fn failed(error: impl Into<String>) -> Certificate {
    Certificate {
        error: Some(error.into()),
        ..Certificate::default()
    }
}

#[async_trait]
impl CertificateWatch for Watch {
    async fn presented(&self, address: &str) -> Certificate {
        let Ok(parsed) = url::Url::parse(address) else {
            return failed("not an address");
        };
        if parsed.scheme() != "https" {
            return failed("not https");
        }
        let (Some(host), Some(port)) = (parsed.host_str(), parsed.port_or_known_default()) else {
            return failed("no host");
        };
        let host = host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .to_string();
        let roots = match &self.roots {
            Ok(roots) => roots.clone(),
            Err(error) => return failed(error.clone()),
        };
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let inner =
            match WebPkiServerVerifier::builder_with_provider(roots, provider.clone()).build() {
                Ok(inner) => inner,
                Err(error) => return failed(error.to_string()),
            };
        let recording = Arc::new(Recording {
            inner,
            seen: Mutex::new(None),
        });
        let config = match rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
        {
            Ok(builder) => builder
                .dangerous()
                .with_custom_certificate_verifier(recording.clone())
                .with_no_client_auth(),
            Err(error) => return failed(error.to_string()),
        };
        let Ok(name) = ServerName::try_from(host.clone()) else {
            return failed("not a host name");
        };
        let connector = tokio_rustls::TlsConnector::from(Arc::new(config));
        let handshake = async {
            let stream = tokio::net::TcpStream::connect((host.as_str(), port)).await?;
            connector.connect(name, stream).await.map(|_| ())
        };
        let outcome = tokio::time::timeout(self.limit, handshake).await;
        let seen = recording.seen.lock().ok().and_then(|seen| seen.clone());
        match (seen, outcome) {
            (Some((der, trusted)), _) => match not_after(&der) {
                Some(end) => Certificate {
                    not_after: Some(end),
                    trusted: Some(trusted),
                    error: None,
                },
                None => failed("the certificate cannot be read"),
            },
            (None, Err(_)) => failed("timed out"),
            (None, Ok(Err(error))) => failed(error.to_string()),
            (None, Ok(Ok(()))) => failed("no certificate"),
        }
    }

    fn authorities(&self) -> Vec<(String, Certificate)> {
        use rustls_pki_types::pem::PemObject;
        let mut out = Vec::new();
        for path in &self.files {
            let name = path.display().to_string();
            match CertificateDer::pem_file_iter(path) {
                Err(error) => out.push((name, failed(error.to_string()))),
                Ok(certificates) => {
                    for certificate in certificates {
                        out.push((
                            name.clone(),
                            match certificate {
                                Ok(der) => match not_after(&der) {
                                    Some(end) => Certificate {
                                        not_after: Some(end),
                                        trusted: Some(true),
                                        error: None,
                                    },
                                    None => failed("the certificate cannot be read"),
                                },
                                Err(error) => failed(error.to_string()),
                            },
                        ));
                    }
                }
            }
        }
        out
    }
}

/// One DER element: its tag, its content, and what follows it.
fn element(der: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let (&tag, rest) = der.split_first()?;
    let (&first, rest) = rest.split_first()?;
    let (length, rest) = if first < 0x80 {
        (usize::from(first), rest)
    } else {
        let bytes = usize::from(first & 0x7f);
        if bytes == 0 || bytes > 4 || rest.len() < bytes {
            return None;
        }
        let length = rest[..bytes]
            .iter()
            .fold(0usize, |length, byte| (length << 8) | usize::from(*byte));
        (length, &rest[bytes..])
    };
    (rest.len() >= length).then(|| (tag, &rest[..length], &rest[length..]))
}

/// When the certificate `der` stops being valid, in unix seconds: its
/// `tbsCertificate.validity.notAfter`.
#[must_use]
pub fn not_after(der: &[u8]) -> Option<u64> {
    let (_, certificate, _) = element(der)?;
    let (_, mut tbs, _) = element(certificate)?;
    // [0] version, when present.
    if tbs.first() == Some(&0xa0) {
        tbs = element(tbs)?.2;
    }
    // serialNumber, signature, issuer.
    for _ in 0..3 {
        tbs = element(tbs)?.2;
    }
    let (_, validity, _) = element(tbs)?;
    let (_, _, after) = element(validity)?;
    let (tag, text, _) = element(after)?;
    let text = std::str::from_utf8(text).ok()?;
    let (year, rest) = match tag {
        // UTCTime: YYMMDDHHMMSSZ, 1950 to 2049.
        0x17 => {
            let yy: i64 = text.get(0..2)?.parse().ok()?;
            (if yy >= 50 { 1900 + yy } else { 2000 + yy }, text.get(2..)?)
        }
        // GeneralizedTime: YYYYMMDDHHMMSSZ.
        0x18 => (text.get(0..4)?.parse().ok()?, text.get(4..)?),
        _ => return None,
    };
    let field = |at: usize| -> Option<i64> { rest.get(at..at + 2)?.parse().ok() };
    let (month, day, hour, minute, second) =
        (field(0)?, field(2)?, field(4)?, field(6)?, field(8)?);
    let days = days_from_civil(year, month, day);
    u64::try_from(days * 86_400 + hour * 3_600 + minute * 60 + second).ok()
}

/// Days since 1970-01-01 of a date of the proleptic Gregorian calendar.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let month = (month + 9) % 12;
    let day_of_year = (153 * month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_end_of_a_certificate_is_read_from_its_der() {
        let mut params = rcgen::CertificateParams::new(vec!["example.org".to_string()]).unwrap();
        params.not_after = rcgen::date_time_ymd(2031, 7, 9);
        let key = rcgen::KeyPair::generate().unwrap();
        let certificate = params.self_signed(&key).unwrap();
        // 2031-07-09T00:00:00Z
        assert_eq!(not_after(certificate.der()), Some(1_941_321_600));
        params.not_after = rcgen::date_time_ymd(2049, 12, 31);
        let certificate = params.self_signed(&key).unwrap();
        assert_eq!(not_after(certificate.der()), Some(2_524_521_600));
        params.not_after = rcgen::date_time_ymd(2060, 1, 1);
        let certificate = params.self_signed(&key).unwrap();
        assert_eq!(not_after(certificate.der()), Some(2_840_140_800));
        assert_eq!(not_after(b"\x30\x03\x02\x01\x01"), None);
        assert_eq!(not_after(&[]), None);
    }

    #[test]
    fn days_are_counted_from_1970() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2000, 3, 1), 11_017);
    }

    #[tokio::test]
    async fn an_address_that_is_not_https_is_said_so() {
        let watch = Watch::new(&HttpSettings::default());
        assert_eq!(
            watch.presented("http://192.0.2.10/").await.error.as_deref(),
            Some("not https")
        );
        assert!(watch.authorities().is_empty());
    }
}
