//! Verifies a Sigstore bundle for a blob signed keyless (`cosign sign-blob
//! --bundle`), offline, against the trust root compiled in: what `cosign
//! verify-blob --certificate-identity --certificate-oidc-issuer` checks.
//!
//! 1. The blob's SHA-256 is the bundle's message digest.
//! 2. The signing certificate was issued by Fulcio's intermediate, itself
//!    issued by Fulcio's root.
//! 3. Its key signs the blob.
//! 4. It is a signing certificate (extended key usage `codeSigning`, not a
//!    certificate authority, no extension twice) and names the expected
//!    identity (its URI subject alternative name), issuer (Fulcio's
//!    extension `1.3.6.1.4.1.57264.1.8`, or the older `.1.1`), source
//!    repository (`.1.12`), source ref (`.1.14`) and build trigger
//!    (`.1.20`). A missing extension is a refusal.
//! 5. The Rekor log promised to include the entry (its signed entry
//!    timestamp, verified with the log's key), the entry holds the same
//!    digest, signature and certificate, and its time falls within the
//!    validity of the signing certificate, of Fulcio's intermediate and of
//!    its root.
//!
//! Only bundles of format v0.3 that carry one certificate, a signed blob
//! (not a DSSE envelope) and a Rekor v1 entry with its signed entry
//! timestamp are read; anything else is refused, never taken as verified.

use super::trust_root::{FULCIO_INTERMEDIATE, FULCIO_ROOT, REKOR_KEY};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde::Deserialize;
use sha2::{Digest, Sha256, Sha384, Sha512};
use x509_parser::prelude::{FromDer, GeneralName, X509Certificate};

/// The OpenID Connect issuer of GitHub Actions' workflow tokens.
pub const GITHUB_ACTIONS_ISSUER: &str = "https://token.actions.githubusercontent.com";

/// The only bundle format read.
const BUNDLE_V03: &str = "application/vnd.dev.sigstore.bundle.v0.3+json";

/// Who must have signed: the certificate's identity, its issuer, and what
/// the issuer says about the run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expected<'a> {
    /// The URI the certificate names, such as a workflow's
    /// `https://github.com/<owner>/<repo>/.github/workflows/release.yml@refs/tags/v1.2.3`.
    pub identity: &'a str,
    /// The OpenID Connect issuer that vouched for it.
    pub issuer: &'a str,
    /// The repository the run built (`.1.12`), such as
    /// `https://github.com/<owner>/<repo>`.
    pub repository: &'a str,
    /// The ref the run built (`.1.14`), such as `refs/tags/v1.2.3`.
    pub git_ref: &'a str,
    /// What started the run (`.1.20`), such as `push`.
    pub trigger: &'a str,
}

/// Whom this build trusts: Fulcio's root and intermediate, and the Rekor
/// log's key (all DER).
pub(super) struct Trust {
    root: Vec<u8>,
    intermediate: Vec<u8>,
    rekor_key: Vec<u8>,
}

impl Trust {
    /// Sigstore's public-good instance, compiled in.
    fn public_good() -> Trust {
        Trust {
            root: joined(FULCIO_ROOT),
            intermediate: joined(FULCIO_INTERMEDIATE),
            rekor_key: joined(REKOR_KEY),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Bundle {
    media_type: String,
    verification_material: Material,
    message_signature: Option<MessageSignature>,
    dsse_envelope: Option<serde_json::Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Material {
    certificate: Option<RawBytes>,
    x509_certificate_chain: Option<serde_json::Value>,
    #[serde(default)]
    tlog_entries: Vec<TlogEntry>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawBytes {
    raw_bytes: String,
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
/// let expected = Expected {
///     identity: "https://example.org/workflow",
///     issuer: "https://issuer.example.org",
///     repository: "https://example.org/repository",
///     git_ref: "refs/tags/v1.2.3",
///     trigger: "push",
/// };
/// assert!(verify_blob(b"blob", b"{}", &expected).is_err());
/// ```
pub fn verify_blob(blob: &[u8], bundle: &[u8], expected: &Expected<'_>) -> Result<String, String> {
    verify_with(blob, bundle, expected, &Trust::public_good())
}

/// [`verify_blob`] against `trust`.
#[allow(clippy::too_many_lines)] // one check after the other, in the order of the module's list
fn verify_with(
    blob: &[u8],
    bundle: &[u8],
    expected: &Expected<'_>,
    trust: &Trust,
) -> Result<String, String> {
    let bundle: Bundle = serde_json::from_slice(bundle)
        .map_err(|error| format!("not a Sigstore bundle: {error}"))?;
    if bundle.media_type != BUNDLE_V03 {
        return Err(format!(
            "a bundle of type {}; this build reads only {BUNDLE_V03}",
            bundle.media_type
        ));
    }
    if bundle.dsse_envelope.is_some() {
        return Err("a DSSE envelope, not a signed file; this build does not read it".into());
    }

    // 1. The digest.
    let message = bundle
        .message_signature
        .as_ref()
        .ok_or("the bundle holds no signature over a file")?;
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
    // A v0.3 bundle carries the one certificate; a chain is the older
    // formats' and is not read.
    if material.x509_certificate_chain.is_some() {
        return Err("the bundle carries a certificate chain (an older format); this build reads only one certificate".into());
    }
    let leaf_der = match &material.certificate {
        Some(certificate) => b64("the certificate", &certificate.raw_bytes)?,
        None => return Err("the bundle holds no certificate".into()),
    };
    let (_, leaf) = X509Certificate::from_der(&leaf_der)
        .map_err(|_| "the signing certificate cannot be read")?;
    let (_, intermediate) = X509Certificate::from_der(&trust.intermediate)
        .map_err(|_| "the compiled-in intermediate cannot be read")?;
    let (_, root) = X509Certificate::from_der(&trust.root)
        .map_err(|_| "the compiled-in root cannot be read")?;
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

    // 4. What the certificate is for, and who signed.
    signing_certificate(&leaf)?;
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
    for (oid, what, want) in [
        (SOURCE_REPOSITORY, "source repository", expected.repository),
        (SOURCE_REF, "source ref", expected.git_ref),
        (BUILD_TRIGGER, "build trigger", expected.trigger),
    ] {
        let found =
            fulcio_text(&leaf, oid)?.ok_or_else(|| format!("the certificate names no {what}"))?;
        if found != want {
            return Err(format!("the certificate's {what} is {found}, not {want}"));
        }
    }

    // 5. The log.
    let entry = material
        .tlog_entries
        .first()
        .ok_or("the bundle holds no transparency log entry")?;
    if entry.kind_version.kind != "hashedrekord" {
        return Err(format!("the log entry is a {}", entry.kind_version.kind));
    }
    let rekor_key = &trust.rekor_key;
    if b64("the log's id", &entry.log_id.key_id)? != Sha256::digest(rekor_key).as_slice() {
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
    let (_, spki) = x509_parser::x509::SubjectPublicKeyInfo::from_der(rekor_key)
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
    // The entry is this signature, and only then its time is read.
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
    for (cert, what) in [
        (&leaf, "the signing certificate"),
        (&intermediate, "Fulcio's intermediate"),
        (&root, "Fulcio's root"),
    ] {
        let validity = cert.validity();
        if integrated < validity.not_before.timestamp()
            || integrated > validity.not_after.timestamp()
        {
            return Err(format!(
                "the log recorded the signature outside the validity of {what}"
            ));
        }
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

/// Fulcio's extensions read here.
const ISSUER: &str = "1.3.6.1.4.1.57264.1.8";
const ISSUER_V1: &str = "1.3.6.1.4.1.57264.1.1";
const SOURCE_REPOSITORY: &str = "1.3.6.1.4.1.57264.1.12";
const SOURCE_REF: &str = "1.3.6.1.4.1.57264.1.14";
const BUILD_TRIGGER: &str = "1.3.6.1.4.1.57264.1.20";

/// Checks that `cert` is for signing code: no extension twice, extended
/// key usage `codeSigning`, and not a certificate authority.
fn signing_certificate(cert: &X509Certificate<'_>) -> Result<(), String> {
    cert.extensions_map()
        .map_err(|_| "the signing certificate carries an extension twice")?;
    let usage = cert
        .extended_key_usage()
        .map_err(|_| "the signing certificate's key usage cannot be read")?
        .ok_or("the signing certificate is not for signing code")?;
    if !usage.value.code_signing {
        return Err("the signing certificate is not for signing code".into());
    }
    let constraints = cert
        .basic_constraints()
        .map_err(|_| "the signing certificate's constraints cannot be read")?;
    if constraints.is_some_and(|constraints| constraints.value.ca) {
        return Err("the signing certificate is a certificate authority".into());
    }
    Ok(())
}

/// The text of Fulcio's extension `oid` (a DER `UTF8String`), if present.
fn fulcio_text(cert: &X509Certificate<'_>, oid: &str) -> Result<Option<String>, String> {
    let mut found = None;
    for extension in cert.extensions() {
        if extension.oid.to_id_string() != oid {
            continue;
        }
        if found.is_some() {
            return Err(format!("the certificate carries {oid} twice"));
        }
        let text = der_utf8(extension.value)
            .ok_or_else(|| format!("the certificate's {oid} cannot be read"))?;
        found = Some(
            String::from_utf8(text.to_vec())
                .map_err(|_| format!("the certificate's {oid} is not text"))?,
        );
    }
    Ok(found)
}

/// The content of a DER `UTF8String` that is the whole of `value`.
fn der_utf8(value: &[u8]) -> Option<&[u8]> {
    let (&tag, rest) = value.split_first()?;
    if tag != 0x0c {
        return None;
    }
    let (&first, rest) = rest.split_first()?;
    let (length, content) = match first {
        0..=0x7f => (usize::from(first), rest),
        0x81 => {
            let (&length, content) = rest.split_first()?;
            (usize::from(length), content)
        }
        0x82 => {
            let (bytes, content) = rest.split_at_checked(2)?;
            (
                usize::from(u16::from_be_bytes([bytes[0], bytes[1]])),
                content,
            )
        }
        _ => return None,
    };
    (content.len() == length).then_some(content)
}

/// The OpenID Connect issuer Fulcio wrote into the certificate.
fn issuer_of(cert: &X509Certificate<'_>) -> Result<String, String> {
    if let Some(issuer) = fulcio_text(cert, ISSUER)? {
        return Ok(issuer);
    }
    // The older extension holds the raw text.
    let mut legacy = None;
    for extension in cert.extensions() {
        if extension.oid.to_id_string() == ISSUER_V1 {
            if legacy.is_some() {
                return Err("the certificate names its issuer twice".into());
            }
            legacy = Some(
                String::from_utf8(extension.value.to_vec())
                    .map_err(|_| "the issuer is not text".to_string())?,
            );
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

    const REPOSITORY: &str = "https://github.com/Mpaape/paapeos";
    const REF: &str = "refs/tags/v0.12.0";

    fn expected(identity: &str) -> Expected<'_> {
        Expected {
            identity,
            issuer: GITHUB_ACTIONS_ISSUER,
            repository: REPOSITORY,
            git_ref: REF,
            trigger: "push",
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
            issuer: "https://issuer.example.org",
            ..expected(IDENTITY)
        };
        assert!(verify_blob(SUMS, BUNDLE, &wrong_issuer).is_err());
    }

    #[test]
    fn the_run_must_be_the_tag_push_of_the_repository() {
        let refuse = |expected: Expected<'_>, what: &str| {
            let error = verify_blob(SUMS, BUNDLE, &expected).unwrap_err();
            assert!(error.contains(what), "{error}");
        };
        refuse(
            Expected {
                repository: "https://github.com/owner/fork",
                ..expected(IDENTITY)
            },
            "source repository",
        );
        refuse(
            Expected {
                git_ref: "refs/heads/main",
                ..expected(IDENTITY)
            },
            "source ref",
        );
        refuse(
            Expected {
                trigger: "workflow_dispatch",
                ..expected(IDENTITY)
            },
            "build trigger",
        );
    }

    #[test]
    fn der_text_is_read_strictly() {
        assert_eq!(der_utf8(&[0x0c, 2, b'o', b'k']), Some(&b"ok"[..]));
        let long = [&[0x0c, 0x81, 200][..], &[b'a'; 200]].concat();
        assert_eq!(der_utf8(&long).map(<[u8]>::len), Some(200));
        assert_eq!(der_utf8(&[0x0c, 3, b'o', b'k']), None);
        assert_eq!(der_utf8(&[0x13, 2, b'o', b'k']), None);
        assert_eq!(der_utf8(&[0x0c]), None);
        assert_eq!(der_utf8(&[0x0c, 0x83, 0, 0, 2, b'o', b'k']), None);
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
        // The whole log entry of another real release: its promise is
        // valid, its body is another signature.
        let other: serde_json::Value = serde_json::from_slice(BUNDLE_0110).unwrap();
        let entry = other["verificationMaterial"]["tlogEntries"][0].clone();
        assert!(
            tampered(|b| b["verificationMaterial"]["tlogEntries"][0] = entry)
                .unwrap_err()
                .contains("not this signature")
        );
        // An entry said to be in another log.
        assert!(tampered(|b| {
            b["verificationMaterial"]["tlogEntries"][0]["logId"]["keyId"] =
                STANDARD.encode([7u8; 32]).into();
        })
        .unwrap_err()
        .contains("does not trust"));
    }

    const BUNDLE_0110: &[u8] = include_bytes!("fixtures/SHA256SUMS-0.11.0.sigstore.json");

    #[test]
    fn other_formats_are_refused() {
        // v0.1: the certificate in a chain.
        assert!(tampered(|b| {
            b["mediaType"] = "application/vnd.dev.sigstore.bundle+json;version=0.1".into();
        })
        .unwrap_err()
        .contains("reads only"));
        assert!(tampered(|b| {
            let material = &mut b["verificationMaterial"];
            let certificate = material["certificate"].clone();
            material.as_object_mut().unwrap().remove("certificate");
            material["x509CertificateChain"] = serde_json::json!({ "certificates": [certificate] });
        })
        .unwrap_err()
        .contains("chain"));
        // A DSSE envelope, with or without the signature beside it.
        let dsse = serde_json::json!({
            "payload": STANDARD.encode(b"{}"),
            "payloadType": "application/vnd.in-toto+json",
            "signatures": [{ "sig": STANDARD.encode(b"x") }],
        });
        let with_dsse = dsse.clone();
        assert!(tampered(move |b| b["dsseEnvelope"] = with_dsse)
            .unwrap_err()
            .contains("DSSE"));
        assert!(tampered(move |b| {
            b.as_object_mut().unwrap().remove("messageSignature");
            b["dsseEnvelope"] = dsse;
        })
        .unwrap_err()
        .contains("DSSE"));
    }

    /// A Fulcio, a Rekor and a signed file of their own, so that what the
    /// real release cannot show is shown: a broken chain, times outside a
    /// validity, a certificate that is not for signing.
    mod made_up {
        use super::super::*;
        use rcgen::{
            date_time_ymd, BasicConstraints, CertificateParams, CertifiedIssuer, CustomExtension,
            DistinguishedName, DnType, ExtendedKeyUsagePurpose, IsCa, KeyPair, PublicKeyData,
            SanType, SigningKey, PKCS_ECDSA_P256_SHA256,
        };

        const IDENTITY: &str =
            "https://github.com/owner/repo/.github/workflows/release.yml@refs/tags/v1.0.0";
        const BLOB: &[u8] = b"0000  paapeos-agent-1.0.0-x86_64-unknown-linux-musl.tar.gz\n";
        /// 2030-06-01, inside every validity below unless a test moves it.
        const SIGNED_AT: i64 = 1_906_502_400;

        fn expected() -> Expected<'static> {
            Expected {
                identity: IDENTITY,
                issuer: GITHUB_ACTIONS_ISSUER,
                repository: "https://github.com/owner/repo",
                git_ref: "refs/tags/v1.0.0",
                trigger: "push",
            }
        }

        fn utf8(text: &str) -> Vec<u8> {
            let mut der = vec![0x0c, u8::try_from(text.len()).unwrap()];
            der.extend_from_slice(text.as_bytes());
            der
        }

        /// What a test changes.
        struct Knobs {
            /// The intermediate's validity, in years.
            intermediate_years: (i32, i32),
            /// The signing certificate's validity, in years.
            leaf_years: (i32, i32),
            signed_at: i64,
            code_signing: bool,
            leaf_is_ca: bool,
            /// Fulcio's extensions, as (last arc of the OID, text).
            extensions: Vec<(u64, String)>,
            /// Sign the leaf with an intermediate this trust does not hold.
            foreign_intermediate: bool,
        }

        impl Default for Knobs {
            fn default() -> Knobs {
                Knobs {
                    intermediate_years: (2029, 2031),
                    leaf_years: (2030, 2031),
                    signed_at: SIGNED_AT,
                    code_signing: true,
                    leaf_is_ca: false,
                    extensions: vec![
                        (8, GITHUB_ACTIONS_ISSUER.into()),
                        (12, "https://github.com/owner/repo".into()),
                        (14, "refs/tags/v1.0.0".into()),
                        (20, "push".into()),
                    ],
                    foreign_intermediate: false,
                }
            }
        }

        fn ca(name: &str, years: (i32, i32)) -> CertificateParams {
            let mut params = CertificateParams::default();
            let mut dn = DistinguishedName::new();
            dn.push(DnType::CommonName, name);
            params.distinguished_name = dn;
            params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
            params.not_before = date_time_ymd(years.0, 1, 1);
            params.not_after = date_time_ymd(years.1, 1, 1);
            params
        }

        /// Verifies a bundle made with `knobs`.
        fn verify(knobs: &Knobs) -> Result<String, String> {
            let key = || KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256).unwrap();
            let root = CertifiedIssuer::self_signed(ca("test root", (2020, 2040)), key()).unwrap();
            let intermediate = CertifiedIssuer::signed_by(
                ca("test intermediate", knobs.intermediate_years),
                key(),
                &root,
            )
            .unwrap();
            let foreign =
                CertifiedIssuer::self_signed(ca("test intermediate", (2020, 2040)), key()).unwrap();

            let mut leaf = CertificateParams::default();
            leaf.distinguished_name = DistinguishedName::new();
            leaf.not_before = date_time_ymd(knobs.leaf_years.0, 1, 1);
            leaf.not_after = date_time_ymd(knobs.leaf_years.1, 1, 1);
            leaf.subject_alt_names = vec![SanType::URI(IDENTITY.try_into().unwrap())];
            if knobs.code_signing {
                leaf.extended_key_usages = vec![ExtendedKeyUsagePurpose::CodeSigning];
            } else {
                leaf.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
            }
            leaf.is_ca = if knobs.leaf_is_ca {
                IsCa::Ca(BasicConstraints::Unconstrained)
            } else {
                IsCa::ExplicitNoCa
            };
            leaf.custom_extensions = knobs
                .extensions
                .iter()
                .map(|(arc, text)| {
                    CustomExtension::from_oid_content(
                        &[1, 3, 6, 1, 4, 1, 57264, 1, *arc],
                        utf8(text),
                    )
                })
                .collect();
            let leaf_key = key();
            let signer = if knobs.foreign_intermediate {
                &foreign
            } else {
                &intermediate
            };
            let leaf = leaf.signed_by(&leaf_key, signer).unwrap();

            let signature = leaf_key.sign(BLOB).unwrap();
            let digest = Sha256::digest(BLOB);
            let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
            let body = serde_json::json!({
                "apiVersion": "0.0.1",
                "kind": "hashedrekord",
                "spec": {
                    "data": { "hash": { "algorithm": "sha256", "value": hex } },
                    "signature": {
                        "content": STANDARD.encode(&signature),
                        "publicKey": { "content": STANDARD.encode(leaf.pem()) },
                    },
                },
            });
            let body = STANDARD.encode(serde_json::to_vec(&body).unwrap());
            let rekor = key();
            let rekor_spki = rekor.subject_public_key_info();
            let log_id = Sha256::digest(&rekor_spki);
            let log_hex: String = log_id.iter().map(|byte| format!("{byte:02x}")).collect();
            let payload = format!(
                "{{\"body\":{},\"integratedTime\":{},\"logID\":\"{log_hex}\",\"logIndex\":1}}",
                serde_json::Value::String(body.clone()),
                knobs.signed_at
            );
            let promise = rekor.sign(payload.as_bytes()).unwrap();
            let bundle = serde_json::json!({
                "mediaType": BUNDLE_V03,
                "verificationMaterial": {
                    "certificate": { "rawBytes": STANDARD.encode(leaf.der()) },
                    "tlogEntries": [{
                        "logIndex": "1",
                        "logId": { "keyId": STANDARD.encode(log_id) },
                        "kindVersion": { "kind": "hashedrekord", "version": "0.0.1" },
                        "integratedTime": knobs.signed_at.to_string(),
                        "inclusionPromise": { "signedEntryTimestamp": STANDARD.encode(promise) },
                        "canonicalizedBody": body,
                    }],
                },
                "messageSignature": {
                    "messageDigest": { "algorithm": "SHA2_256", "digest": STANDARD.encode(digest) },
                    "signature": STANDARD.encode(&signature),
                },
            });
            let trust = Trust {
                root: root.der().to_vec(),
                intermediate: intermediate.der().to_vec(),
                rekor_key: rekor_spki,
            };
            verify_with(
                BLOB,
                &serde_json::to_vec(&bundle).unwrap(),
                &expected(),
                &trust,
            )
        }

        fn refused(knobs: &Knobs, what: &str) {
            let error = verify(knobs).unwrap_err();
            assert!(error.contains(what), "expected {what:?}, got {error:?}");
        }

        #[test]
        fn a_bundle_made_right_verifies() {
            assert_eq!(verify(&Knobs::default()), Ok(IDENTITY.to_string()));
        }

        #[test]
        fn a_broken_chain_is_refused() {
            refused(
                &Knobs {
                    foreign_intermediate: true,
                    ..Knobs::default()
                },
                "the signing certificate",
            );
        }

        #[test]
        fn a_time_outside_a_validity_is_refused() {
            // After the signing certificate expired.
            refused(
                &Knobs {
                    signed_at: SIGNED_AT + 400 * 86_400,
                    leaf_years: (2030, 2030),
                    ..Knobs::default()
                },
                "validity of the signing certificate",
            );
            // The intermediate had expired, the leaf had not.
            refused(
                &Knobs {
                    intermediate_years: (2025, 2028),
                    leaf_years: (2029, 2031),
                    ..Knobs::default()
                },
                "validity of Fulcio's intermediate",
            );
        }

        #[test]
        fn only_a_code_signing_leaf_is_taken() {
            refused(
                &Knobs {
                    code_signing: false,
                    ..Knobs::default()
                },
                "not for signing code",
            );
            refused(
                &Knobs {
                    leaf_is_ca: true,
                    ..Knobs::default()
                },
                "certificate authority",
            );
        }

        #[test]
        fn fulcios_extensions_must_be_there_once() {
            for arc in [12, 14, 20] {
                let mut knobs = Knobs::default();
                knobs.extensions.retain(|(other, _)| *other != arc);
                refused(&knobs, "names no");
            }
            let mut twice = Knobs::default();
            twice.extensions.push((14, "refs/tags/v1.0.0".into()));
            refused(&twice, "twice");
        }
    }
}
