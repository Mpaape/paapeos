//! Reading certificates: an authority's subject, end and name constraints,
//! and what a certificate a service presents says about itself. Public
//! data only; a block that holds a private key is refused and dropped.

use paapeos_core::exposure::certs::{fingerprint, pem, Authority, NameConstraints};
use paapeos_core::exposure::Network;
use std::net::IpAddr;
use x509_parser::extensions::{GeneralName, ParsedExtension};
use x509_parser::prelude::{FromDer, X509Certificate};

/// What a certificate says about itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Described {
    /// Its subject.
    pub subject: String,
    /// Its issuer.
    pub issuer: String,
    /// Its DNS names and addresses (subject alternative names).
    pub names: Vec<String>,
    /// When it starts being valid, in Unix seconds.
    pub not_before: Option<u64>,
    /// When it stops being valid, in Unix seconds.
    pub not_after: Option<u64>,
    /// Whether its issuer is its subject.
    pub self_issued: bool,
    /// Its name constraints, when it has the extension.
    pub constraints: Option<NameConstraints>,
}

/// Reads the certificate `der`.
///
/// # Errors
///
/// A message when it is not a certificate.
pub fn describe(der: &[u8]) -> Result<Described, String> {
    let (_, certificate) = X509Certificate::from_der(der).map_err(|e| e.to_string())?;
    let mut names = Vec::new();
    let mut constraints = None;
    for extension in certificate.extensions() {
        match extension.parsed_extension() {
            ParsedExtension::SubjectAlternativeName(san) => {
                for name in &san.general_names {
                    match name {
                        GeneralName::DNSName(dns) => names.push((*dns).to_string()),
                        GeneralName::IPAddress(bytes) => {
                            if let Some(address) = address(bytes) {
                                names.push(address.to_string());
                            }
                        }
                        _ => {}
                    }
                }
            }
            ParsedExtension::NameConstraints(found) => {
                let mut out = NameConstraints {
                    critical: extension.critical,
                    ..NameConstraints::default()
                };
                for subtree in found.permitted_subtrees.iter().flatten() {
                    match &subtree.base {
                        GeneralName::DNSName(dns) => out.permitted_names.push((*dns).to_string()),
                        GeneralName::IPAddress(bytes) => {
                            out.permitted_networks.extend(network(bytes));
                        }
                        _ => {}
                    }
                }
                for subtree in found.excluded_subtrees.iter().flatten() {
                    match &subtree.base {
                        GeneralName::DNSName(dns) => out.excluded_names.push((*dns).to_string()),
                        GeneralName::IPAddress(bytes) => {
                            out.excluded_networks.extend(network(bytes));
                        }
                        _ => {}
                    }
                }
                constraints = Some(out);
            }
            _ => {}
        }
    }
    let subject = certificate.subject().to_string();
    let issuer = certificate.issuer().to_string();
    Ok(Described {
        self_issued: certificate.subject().as_raw() == certificate.issuer().as_raw(),
        subject,
        issuer,
        names,
        not_before: u64::try_from(certificate.validity().not_before.timestamp()).ok(),
        not_after: u64::try_from(certificate.validity().not_after.timestamp()).ok(),
        constraints,
    })
}

fn address(bytes: &[u8]) -> Option<IpAddr> {
    match bytes.len() {
        4 => Some(IpAddr::from(<[u8; 4]>::try_from(bytes).ok()?)),
        16 => Some(IpAddr::from(<[u8; 16]>::try_from(bytes).ok()?)),
        _ => None,
    }
}

/// An address and its mask, as name constraints encode a network.
fn network(bytes: &[u8]) -> Option<Network> {
    let half = bytes.len() / 2;
    let (base, mask) = bytes.split_at(half);
    let base = address(base)?;
    let mut prefix: u8 = 0;
    let mut ended = false;
    for byte in mask {
        for bit in (0..8).rev() {
            if byte >> bit & 1 == 1 {
                if ended {
                    return None;
                }
                prefix += 1;
            } else {
                ended = true;
            }
        }
    }
    Network::parse(&format!("{base}/{prefix}"))
}

/// Whether `text` holds a private key of any kind.
#[must_use]
pub fn holds_private_key(text: &[u8]) -> bool {
    text.windows(11).any(|window| window == b"PRIVATE KEY")
}

/// The authority of the first certificate of the PEM `text`.
///
/// # Errors
///
/// A message when `text` holds a private key (it is not read further), or
/// no certificate.
pub fn authority(text: &[u8]) -> Result<Authority, String> {
    if holds_private_key(text) {
        return Err(
            "this file holds a private key: give paapeOS the authority's certificate only"
                .to_string(),
        );
    }
    let text = std::str::from_utf8(text).map_err(|_| "not a PEM file".to_string())?;
    let der = paapeos_core::exposure::certs::der_of(text)
        .ok_or_else(|| "no certificate in it".to_string())?;
    authority_of(&der)
}

/// The authority of the certificate `der`.
///
/// # Errors
///
/// A message when it is not a certificate.
pub fn authority_of(der: &[u8]) -> Result<Authority, String> {
    let described = describe(der)?;
    Ok(Authority {
        subject: described.subject,
        fingerprint: fingerprint(der),
        not_after: described.not_after,
        constraints: described.constraints,
        pem: pem(der),
    })
}
