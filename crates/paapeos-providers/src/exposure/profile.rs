//! The iPhone profile, signed (ADR 55): CMS (RFC 5652) with the profile
//! inside and the certificate's chain beside it, as Apple's devices read a
//! signed configuration profile.
//!
//! `cms` gives the structures and `rustls` makes the signature. This is the
//! one adapter here that reads a private key: for each signature, from the
//! file the owner names, and no error says anything of what the file holds.

use super::issuers::{read_certificate_file, read_small_file};
use super::x509::{describe, Described};
use cms::cert::{CertificateChoices, IssuerAndSerialNumber};
use cms::content_info::{CmsVersion, ContentInfo};
use cms::signed_data::{
    CertificateSet, EncapsulatedContentInfo, SignedData, SignerIdentifier, SignerInfo, SignerInfos,
};
use paapeos_core::async_trait;
use paapeos_core::exposure::certs::{ProfileSigner, SignedBy, SignedProfile};
use paapeos_core::ports::{ProviderError, ProviderResult};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::sign::{CertifiedKey, SigningKey};
use rustls::SignatureScheme;
use sha2::{Digest, Sha256, Sha384};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use x509_cert::attr::{Attribute, AttributeValue, Attributes};
use x509_cert::der::asn1::{Any, Null, ObjectIdentifier, OctetString, SetOfVec, UtcTime};
use x509_cert::der::{self, Decode, Encode};
use x509_cert::spki::AlgorithmIdentifierOwned;
use x509_cert::Certificate;
use x509_parser::prelude::{FromDer, X509Certificate};

const DATA: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.7.1");
const SIGNED_DATA: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.7.2");
const CONTENT_TYPE: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.9.3");
const MESSAGE_DIGEST: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.9.4");
const SIGNING_TIME: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.9.5");
const SHA_256: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.16.840.1.101.3.4.2.1");
const SHA_384: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.16.840.1.101.3.4.2.2");
const RSA: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.1");
const ECDSA_SHA_256: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.10045.4.3.2");
const ECDSA_SHA_384: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.10045.4.3.3");

/// The kinds of signature made, one for each kind of key.
const SCHEMES: [SignatureScheme; 3] = [
    SignatureScheme::RSA_PKCS1_SHA256,
    SignatureScheme::ECDSA_NISTP256_SHA256,
    SignatureScheme::ECDSA_NISTP384_SHA384,
];

fn invalid(message: impl Into<String>) -> ProviderError {
    ProviderError::Invalid(message.into())
}

/// Signs with the certificate and the key of two PEM files.
pub struct PemSigner {
    certificate: PathBuf,
    key: PathBuf,
}

impl PemSigner {
    /// A signer over the certificate's file, its chain after it, and the
    /// file of its key. Neither is read until something is signed.
    #[must_use]
    pub fn new(certificate: PathBuf, key: PathBuf) -> PemSigner {
        PemSigner { certificate, key }
    }

    /// The certificate and those after it, in the order of the file.
    fn chain(&self) -> ProviderResult<Vec<CertificateDer<'static>>> {
        let bytes = read_certificate_file(&self.certificate).map_err(invalid)?;
        let chain: Vec<_> = CertificateDer::pem_slice_iter(&bytes)
            .collect::<Result<_, _>>()
            .map_err(|_| invalid(format!("{}: not a PEM file", self.certificate.display())))?;
        if chain.is_empty() {
            return Err(invalid(format!(
                "{}: no certificate in it",
                self.certificate.display()
            )));
        }
        Ok(chain)
    }
}

#[async_trait]
impl ProfileSigner for PemSigner {
    async fn sign(&self, profile: &[u8], now: u64) -> ProviderResult<SignedProfile> {
        let chain = self.chain()?;
        let by = describe(&chain[0]).map_err(|_| {
            invalid(format!(
                "{}: its certificate cannot be read",
                self.certificate.display()
            ))
        })?;
        usable(&chain[0], &by, now)?;
        let key = private_key(&self.key)?;
        let pair = CertifiedKey::new(chain, key);
        pair.keys_match()
            .map_err(|_| invalid("the key of the profile's certificate is another one's"))?;
        // The root is left out: a device trusts the one it has, or none.
        let sent = pair.cert.iter().enumerate().filter(|(at, der)| {
            *at == 0 || !describe(der.as_ref()).is_ok_and(|found| found.self_issued)
        });
        let sent: Vec<&[u8]> = sent.map(|(_, der)| der.as_ref()).collect();
        Ok(SignedProfile {
            bytes: signed(profile, &sent, &*pair.key, now)?,
            by: SignedBy {
                subject: by.subject,
                issuer: by.issuer,
                not_after: by.not_after,
            },
        })
    }
}

/// Refuses a certificate no device would take a signature of, and an
/// authority's: paapeOS does not hold the house's authority's key.
fn usable(der: &[u8], described: &Described, now: u64) -> ProviderResult<()> {
    if described.not_after.is_none_or(|end| end <= now) {
        return Err(invalid("the certificate that signs the profile has ended"));
    }
    if described.not_before.is_none_or(|start| start > now) {
        return Err(invalid(
            "the certificate that signs the profile is not valid yet",
        ));
    }
    let authority = X509Certificate::from_der(der)
        .ok()
        .and_then(|(_, read)| Some(read.basic_constraints().ok()??.value.ca));
    if authority == Some(true) {
        return Err(invalid(
            "the profile is signed with a certificate an authority issued, never with the authority's own",
        ));
    }
    Ok(())
}

/// The key of `path`. No error repeats anything of the file.
fn private_key(path: &Path) -> ProviderResult<Arc<dyn SigningKey>> {
    let bytes = read_small_file(path).map_err(invalid)?;
    let key = PrivateKeyDer::from_pem_slice(&bytes)
        .map_err(|_| invalid(format!("{}: no private key in it", path.display())))?;
    rustls::crypto::ring::sign::any_supported_type(&key).map_err(|_| {
        invalid(format!(
            "{}: not an RSA key, nor an ECDSA one of P-256 or P-384",
            path.display()
        ))
    })
}

/// `profile` inside a CMS `SignedData`, with `chain`, whose first
/// certificate is that of `key`.
fn signed(
    profile: &[u8],
    chain: &[&[u8]],
    key: &dyn SigningKey,
    now: u64,
) -> ProviderResult<Vec<u8>> {
    let signer = key
        .choose_scheme(&SCHEMES)
        .ok_or_else(|| invalid("the profile is signed with an RSA or an ECDSA key"))?;
    let unwritten = |_: der::Error| invalid("the profile's signature could not be written");
    let (digest_oid, digest, signature_algorithm) = match signer.scheme() {
        SignatureScheme::RSA_PKCS1_SHA256 => (
            SHA_256,
            Sha256::digest(profile).to_vec(),
            AlgorithmIdentifierOwned {
                oid: RSA,
                parameters: Some(Any::encode_from(&Null).map_err(unwritten)?),
            },
        ),
        SignatureScheme::ECDSA_NISTP256_SHA256 => (
            SHA_256,
            Sha256::digest(profile).to_vec(),
            algorithm(ECDSA_SHA_256),
        ),
        _ => (
            SHA_384,
            Sha384::digest(profile).to_vec(),
            algorithm(ECDSA_SHA_384),
        ),
    };
    let attributes = attributes(digest, now).map_err(unwritten)?;
    // What is signed is the attributes, as the set they are.
    let signature = signer
        .sign(&attributes.to_der().map_err(unwritten)?)
        .map_err(|_| invalid("the profile could not be signed with that key"))?;

    let certificates = chain
        .iter()
        .map(|der| certificate(der))
        .collect::<ProviderResult<Vec<_>>>()?;
    let tbs = certificates[0].tbs_certificate();
    let sid = SignerIdentifier::IssuerAndSerialNumber(IssuerAndSerialNumber {
        issuer: tbs.issuer().clone(),
        serial_number: tbs.serial_number().clone(),
    });
    let build = || -> der::Result<Vec<u8>> {
        let signer = SignerInfo {
            version: CmsVersion::V1,
            sid,
            digest_alg: algorithm(digest_oid),
            signed_attrs: Some(attributes),
            signature_algorithm,
            signature: OctetString::new(signature)?,
            unsigned_attrs: None,
        };
        let data = SignedData {
            version: CmsVersion::V1,
            digest_algorithms: SetOfVec::try_from(vec![algorithm(digest_oid)])?,
            encap_content_info: EncapsulatedContentInfo {
                econtent_type: DATA,
                econtent: Some(Any::encode_from(&OctetString::new(profile)?)?),
            },
            certificates: Some(CertificateSet::try_from(
                certificates
                    .into_iter()
                    .map(CertificateChoices::Certificate)
                    .collect::<Vec<_>>(),
            )?),
            crls: None,
            signer_infos: SignerInfos::try_from(vec![signer])?,
        };
        ContentInfo {
            content_type: SIGNED_DATA,
            content: Any::encode_from(&data)?,
        }
        .to_der()
    };
    build().map_err(unwritten)
}

/// The certificate `der`, which has to come out again as it went in: its
/// signature is over those bytes.
fn certificate(der: &[u8]) -> ProviderResult<Certificate> {
    Certificate::from_der(der)
        .ok()
        .filter(|read| read.to_der().is_ok_and(|written| written == der))
        .ok_or_else(|| {
            invalid("a certificate of the profile's chain is not written as the standard says")
        })
}

fn algorithm(oid: ObjectIdentifier) -> AlgorithmIdentifierOwned {
    AlgorithmIdentifierOwned {
        oid,
        parameters: None,
    }
}

fn attributes(digest: Vec<u8>, now: u64) -> der::Result<Attributes> {
    let one = |oid, value: AttributeValue| -> der::Result<Attribute> {
        Ok(Attribute {
            oid,
            values: SetOfVec::try_from(vec![value])?,
        })
    };
    let at = UtcTime::from_unix_duration(Duration::from_secs(now))?;
    SetOfVec::try_from(vec![
        one(CONTENT_TYPE, Any::encode_from(&DATA)?)?,
        one(SIGNING_TIME, Any::encode_from(&at)?)?,
        one(
            MESSAGE_DIGEST,
            Any::encode_from(&OctetString::new(digest)?)?,
        )?,
    ])
}

#[cfg(test)]
mod tests;
