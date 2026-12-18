//! Verifies a Sigstore bundle for a blob signed keyless (`cosign sign-blob
//! --bundle`), offline, against the trust root compiled in: what `cosign
//! verify-blob --certificate-identity --certificate-oidc-issuer` checks.
//!
//! 1. The blob's SHA-256 is the bundle's message digest.
//! 2. The signing certificate was issued by Fulcio's intermediate, itself
//!    issued by Fulcio's root.
//! 3. Its key signs the blob.
//! 4. It names the expected identity (its URI subject alternative name)
//!    and issuer (Fulcio's extension `1.3.6.1.4.1.57264.1.8`, or the older
//!    `.1.1`).
//! 5. The Rekor log promised to include the entry (its signed entry
//!    timestamp, verified with the log's key), the entry holds the same
//!    digest, signature and certificate, and its time falls within the
//!    certificate's validity.
//!
//! Only bundles with a Rekor v1 entry and its signed entry timestamp are
//! read; anything else is refused, never taken as verified.

use super::trust_root::{FULCIO_INTERMEDIATE, FULCIO_ROOT, REKOR_KEY};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde::Deserialize;
use sha2::{Digest, Sha256, Sha384, Sha512};
use x509_parser::prelude::{FromDer, GeneralName, X509Certificate};

/// The OpenID Connect issuer of GitHub Actions' workflow tokens.
pub const GITHUB_ACTIONS_ISSUER: &str = "https://token.actions.githubusercontent.com";

/// Who must have signed: the certificate's identity and its issuer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expected<'a> {
    /// The URI the certificate names, such as a workflow's
    /// `https://github.com/<owner>/<repo>/.github/workflows/release.yml@refs/tags/v1.2.3`.
    pub identity: &'a str,
    /// The OpenID Connect issuer that vouched for it.
    pub issuer: &'a str,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Bundle {
    media_type: String,
    verification_material: Material,
    message_signature: MessageSignature,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Material {
    certificate: Option<RawBytes>,
    x509_certificate_chain: Option<Chain>,
    #[serde(default)]
    tlog_entries: Vec<TlogEntry>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawBytes {
    raw_bytes: String,
}

#[derive(Deserialize)]
struct Chain {
    certificates: Vec<RawBytes>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TlogEntry {
    log_index: String,
    log_id: LogId,
    kind_version: KindVersion,
    integrated_time: String,
    inclusion_promise: Option<Promise>,
    canonicalized_body: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LogId {
    key_id: String,
}

#[derive(Deserialize)]
struct KindVersion {
    kind: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Promise {
    signed_entry_timestamp: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MessageSignature {
    message_digest: MessageDigest,
    signature: String,
}

#[derive(Deserialize)]
struct MessageDigest {
    algorithm: String,
    digest: String,
}

/// The `hashedrekord` entry the log recorded.
#[derive(Deserialize)]
struct Rekord {
    kind: String,
    spec: RekordSpec,
}

#[derive(Deserialize)]
struct RekordSpec {
    data: RekordData,
    signature: RekordSignature,
}

#[derive(Deserialize)]
struct RekordData {
    hash: RekordHash,
}

#[derive(Deserialize)]
struct RekordHash {
    algorithm: String,
    value: String,
}

#[derive(Deserialize)]
struct RekordSignature {
    content: String,
    #[serde(rename = "publicKey")]
    public_key: RekordKey,
}

#[derive(Deserialize)]
struct RekordKey {
    content: String,
}

fn b64(what: &str, text: &str) -> Result<Vec<u8>, String> {
    STANDARD
        .decode(text.trim())
        .map_err(|_| format!("{what} is not base64"))
}

fn joined(pieces: &[&str]) -> Vec<u8> {
    // Compiled in and checked by a test: never fails.
    STANDARD.decode(pieces.concat()).unwrap_or_default()
}

/// Verifies `bundle` (the JSON of a Sigstore bundle) for `blob`, signed by
/// `expected`. Answers the identity the certificate names.
///
/// # Errors
///
/// A sentence saying which check failed. Nothing is fetched: a failure is
/// final.
///
/// # Examples
///
/// ```
/// use paapeos_providers::releases::sigstore::{verify_blob, Expected};
///
/// let expected = Expected { identity: "https://example.org/workflow", issuer: "https://issuer.example.org" };
/// assert!(verify_blob(b"blob", b"{}", &expected).is_err());
/// ```
pub fn verify_blob(blob: &[u8], bundle: &[u8], expected: &Expected<'_>) -> Result<String, String> {
    let bundle: Bundle = serde_json::from_slice(bundle)
        .map_err(|error| format!("not a Sigstore bundle: {error}"))?;
    if !bundle
        .media_type
        .starts_with("application/vnd.dev.sigstore.bundle")
    {
        return Err(format!("unknown bundle type {}", bundle.media_type));
    }

    // 1. The digest.
    let message = &bundle.message_signature;
    if message.message_digest.algorithm != "SHA2_256" {
        return Err(format!(
            "the digest is {}, not SHA2_256",
            message.message_digest.algorithm
        ));
    }
    let digest = Sha256::digest(blob);
    if b64("the digest", &message.message_digest.digest)? != digest.as_slice() {
        return Err("the file is not the one that was signed".into());
    }

    // 2. The certificate and its chain.
    let material = &bundle.verification_material;
    let leaf_der = match (&material.certificate, &material.x509_certificate_chain) {
        (Some(certificate), _) => b64("the certificate", &certificate.raw_bytes)?,
        (None, Some(chain)) => b64(
            "the certificate",
            &chain
                .certificates
                .first()
                .ok_or("the bundle holds no certificate")?
                .raw_bytes,
        )?,
        (None, None) => return Err("the bundle holds no certificate".into()),
    };
    let (_, leaf) = X509Certificate::from_der(&leaf_der)
        .map_err(|_| "the signing certificate cannot be read")?;
    let intermediate_der = joined(FULCIO_INTERMEDIATE);
    let root_der = joined(FULCIO_ROOT);
    let (_, intermediate) = X509Certificate::from_der(&intermediate_der)
        .map_err(|_| "the compiled-in intermediate cannot be read")?;
    let (_, root) =
        X509Certificate::from_der(&root_der).map_err(|_| "the compiled-in root cannot be read")?;
    signed_by(&intermediate, &root).map_err(|e| format!("Fulcio's intermediate: {e}"))?;
    if leaf.issuer().as_raw() != intermediate.subject().as_raw() {
        return Err("the signing certificate was not issued by Sigstore's Fulcio".into());
    }
    signed_by(&leaf, &intermediate).map_err(|e| format!("the signing certificate: {e}"))?;

    // 3. The signature over the blob.
    let signature = b64("the signature", &message.signature)?;
    verify_ecdsa(
        leaf.public_key().subject_public_key.data.as_ref(),
        curve_of(&leaf)?,
        &digest,
        &signature,
    )
    .map_err(|e| format!("the signature over the file: {e}"))?;

    // 4. Who signed.
    let identity = identity_of(&leaf)?;
    if identity != expected.identity {
        return Err(format!(
            "signed by {identity}, not by {}",
            expected.identity
        ));
    }
    let issuer = issuer_of(&leaf)?;
    if issuer != expected.issuer {
        return Err(format!(
            "the signer was vouched for by {issuer}, not {}",
            expected.issuer
        ));
    }

    // 5. The log.
    let entry = material
        .tlog_entries
        .first()
        .ok_or("the bundle holds no transparency log entry")?;
    if entry.kind_version.kind != "hashedrekord" {
        return Err(format!("the log entry is a {}", entry.kind_version.kind));
    }
    let rekor_key = joined(REKOR_KEY);
    if b64("the log's id", &entry.log_id.key_id)? != Sha256::digest(&rekor_key).as_slice() {
        return Err("the entry is in a log this build does not trust".into());
    }
    let promise = entry.inclusion_promise.as_ref().ok_or(
        "the entry has no signed entry timestamp (a Rekor v2 bundle?); this build cannot verify it",
    )?;
    let integrated: i64 = entry
        .integrated_time
        .parse()
        .map_err(|_| "the entry's time is not a number")?;
    let index: u64 = entry
        .log_index
        .parse()
        .map_err(|_| "the entry's index is not a number")?;
    let log_id_hex: String = b64("the log's id", &entry.log_id.key_id)?
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    // Canonical JSON: keys in order, no spaces.
    let payload = format!(
        "{{\"body\":{},\"integratedTime\":{integrated},\"logID\":\"{log_id_hex}\",\"logIndex\":{index}}}",
        serde_json::Value::String(entry.canonicalized_body.clone())
    );
    let (_, spki) = x509_parser::x509::SubjectPublicKeyInfo::from_der(&rekor_key)
        .map_err(|_| "the compiled-in log key cannot be read")?;
    verify_ecdsa(
        spki.subject_public_key.data.as_ref(),
        Curve::P256,
        &Sha256::digest(payload.as_bytes()),
        &b64(
            "the signed entry timestamp",
            &promise.signed_entry_timestamp,
        )?,
    )
    .map_err(|e| format!("the log's promise: {e}"))?;
    let validity = leaf.validity();
    if integrated < validity.not_before.timestamp() || integrated > validity.not_after.timestamp() {
        return Err("the log recorded the signature outside the certificate's validity".into());
    }
    let body = b64("the log entry", &entry.canonicalized_body)?;
    let rekord: Rekord =
        serde_json::from_slice(&body).map_err(|_| "the log entry cannot be read")?;
    let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    let same_cert = pem_der(&b64(
        "the logged key",
        &rekord.spec.signature.public_key.content,
    )?)
    .is_some_and(|der| der == leaf_der);
    if rekord.kind != "hashedrekord"
        || rekord.spec.data.hash.algorithm != "sha256"
        || rekord.spec.data.hash.value != hex
        || b64("the logged signature", &rekord.spec.signature.content)? != signature
        || !same_cert
    {
        return Err("the log entry is not this signature".into());
    }
    Ok(identity)
}

/// The DER inside a PEM certificate.
fn pem_der(pem: &[u8]) -> Option<Vec<u8>> {
    let text = std::str::from_utf8(pem).ok()?;
    let body: String = text
        .lines()
        .filter(|line| !line.starts_with("-----"))
        .collect();
    STANDARD.decode(body.trim()).ok()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Curve {
    P256,
    P384,
}

fn curve_of(cert: &X509Certificate<'_>) -> Result<Curve, String> {
    let params = cert
        .public_key()
        .algorithm
        .parameters
        .as_ref()
        .and_then(|any| any.as_oid().ok())
        .map(|oid| oid.to_id_string());
    match params.as_deref() {
        Some("1.2.840.10045.3.1.7") => Ok(Curve::P256),
        Some("1.3.132.0.34") => Ok(Curve::P384),
        other => Err(format!(
            "a key on a curve this build does not know ({other:?})"
        )),
    }
}

/// Checks that `cert` was signed by `issuer`'s key.
fn signed_by(cert: &X509Certificate<'_>, issuer: &X509Certificate<'_>) -> Result<(), String> {
    let tbs = cert.tbs_certificate.as_ref();
    let digest: Vec<u8> = match cert.signature_algorithm.algorithm.to_id_string().as_str() {
        "1.2.840.10045.4.3.2" => Sha256::digest(tbs).to_vec(),
        "1.2.840.10045.4.3.3" => Sha384::digest(tbs).to_vec(),
        "1.2.840.10045.4.3.4" => Sha512::digest(tbs).to_vec(),
        other => {
            return Err(format!(
                "signed with an algorithm this build does not know ({other})"
            ))
        }
    };
    verify_ecdsa(
        issuer.public_key().subject_public_key.data.as_ref(),
        curve_of(issuer)?,
        &digest,
        cert.signature_value.data.as_ref(),
    )
}

fn verify_ecdsa(point: &[u8], curve: Curve, digest: &[u8], der: &[u8]) -> Result<(), String> {
    use p256::ecdsa::signature::hazmat::PrehashVerifier;
    let bad = |_| "the signature does not verify".to_string();
    match curve {
        Curve::P256 => {
            let key = p256::ecdsa::VerifyingKey::from_sec1_bytes(point)
                .map_err(|_| "the key cannot be read")?;
            let signature = p256::ecdsa::Signature::from_der(der)
                .map_err(|_| "the signature cannot be read")?;
            key.verify_prehash(digest, &signature).map_err(bad)
        }
        Curve::P384 => {
            let key = p384::ecdsa::VerifyingKey::from_sec1_bytes(point)
                .map_err(|_| "the key cannot be read")?;
            let signature = p384::ecdsa::Signature::from_der(der)
                .map_err(|_| "the signature cannot be read")?;
            key.verify_prehash(digest, &signature).map_err(bad)
        }
    }
}

/// The URI the certificate names as its subject.
fn identity_of(cert: &X509Certificate<'_>) -> Result<String, String> {
    let names = cert
        .subject_alternative_name()
        .map_err(|_| "the certificate's names cannot be read")?
        .ok_or("the certificate names nobody")?;
    names
        .value
        .general_names
        .iter()
        .find_map(|name| match name {
            GeneralName::URI(uri) => Some((*uri).to_string()),
            _ => None,
        })
        .ok_or_else(|| "the certificate names no workflow".to_string())
}

/// The OpenID Connect issuer Fulcio wrote into the certificate.
fn issuer_of(cert: &X509Certificate<'_>) -> Result<String, String> {
    let mut legacy = None;
    for extension in cert.extensions() {
        match extension.oid.to_id_string().as_str() {
            // A DER UTF8String.
            "1.3.6.1.4.1.57264.1.8" => {
                let value = extension.value;
                if value.len() >= 2 && value[0] == 0x0c && usize::from(value[1]) == value.len() - 2
                {
                    return String::from_utf8(value[2..].to_vec())
                        .map_err(|_| "the issuer is not text".to_string());
                }
                return Err("the issuer cannot be read".into());
            }
            // The raw text.
            "1.3.6.1.4.1.57264.1.1" => {
                legacy = String::from_utf8(extension.value.to_vec()).ok();
            }
            _ => {}
        }
    }
    legacy.ok_or_else(|| "the certificate names no issuer".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SUMS: &[u8] = include_bytes!("fixtures/SHA256SUMS-0.12.0");
    const BUNDLE: &[u8] = include_bytes!("fixtures/SHA256SUMS-0.12.0.sigstore.json");
    const IDENTITY: &str =
        "https://github.com/Mpaape/paapeos/.github/workflows/release.yml@refs/tags/v0.12.0";

    fn expected(identity: &str) -> Expected<'_> {
        Expected {
            identity,
            issuer: GITHUB_ACTIONS_ISSUER,
        }
    }

    #[test]
    fn the_trust_root_is_whole() {
        for pieces in [FULCIO_ROOT, FULCIO_INTERMEDIATE, REKOR_KEY] {
            assert!(STANDARD.decode(pieces.concat()).is_ok());
        }
    }

    #[test]
    fn a_real_release_verifies() {
        assert_eq!(
            verify_blob(SUMS, BUNDLE, &expected(IDENTITY)),
            Ok(IDENTITY.to_string())
        );
    }

    #[test]
    fn another_identity_or_issuer_is_refused() {
        let other = IDENTITY.replace("v0.12.0", "v0.12.1");
        assert!(verify_blob(SUMS, BUNDLE, &expected(&other))
            .unwrap_err()
            .contains("not by"));
        let wrong_issuer = Expected {
            identity: IDENTITY,
            issuer: "https://issuer.example.org",
        };
        assert!(verify_blob(SUMS, BUNDLE, &wrong_issuer).is_err());
    }

    #[test]
    fn a_changed_file_is_refused() {
        let mut changed = SUMS.to_vec();
        changed[0] ^= 1;
        assert!(verify_blob(&changed, BUNDLE, &expected(IDENTITY))
            .unwrap_err()
            .contains("not the one"));
    }

    /// Changes one field of the bundle, keeping the file.
    fn tampered(change: impl FnOnce(&mut serde_json::Value)) -> Result<String, String> {
        let mut bundle: serde_json::Value = serde_json::from_slice(BUNDLE).unwrap();
        change(&mut bundle);
        verify_blob(
            SUMS,
            &serde_json::to_vec(&bundle).unwrap(),
            &expected(IDENTITY),
        )
    }

    #[test]
    fn a_tampered_bundle_is_refused() {
        // Another signature over the same digest.
        assert!(tampered(|b| {
            let sig = b["messageSignature"]["signature"]
                .as_str()
                .unwrap()
                .to_string();
            let mut raw = STANDARD.decode(sig).unwrap();
            let last = raw.len() - 1;
            raw[last] ^= 1;
            b["messageSignature"]["signature"] = STANDARD.encode(raw).into();
        })
        .is_err());
        // Another time than the log signed.
        assert!(tampered(|b| {
            b["verificationMaterial"]["tlogEntries"][0]["integratedTime"] = "1797567343".into();
        })
        .unwrap_err()
        .contains("promise"));
        // No promise from the log.
        assert!(tampered(|b| {
            b["verificationMaterial"]["tlogEntries"][0]
                .as_object_mut()
                .unwrap()
                .remove("inclusionPromise");
        })
        .unwrap_err()
        .contains("Rekor v2"));
        // No log entry at all.
        assert!(tampered(|b| {
            b["verificationMaterial"]["tlogEntries"] = serde_json::json!([]);
        })
        .is_err());
        // A certificate that is not Fulcio's.
        assert!(tampered(|b| {
            b["verificationMaterial"]["certificate"]["rawBytes"] = FULCIO_ROOT.concat().into();
        })
        .is_err());
    }
}
