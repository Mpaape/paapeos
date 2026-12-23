//! Releases signed by a made-up Sigstore, for tests: a Fulcio, a Rekor and
//! their [`Trust`], different on every call. Behind the feature `testing`,
//! which no shipped program turns on.

use crate::sigstore::{Trust, BUNDLE_V03, GITHUB_ACTIONS_ISSUER};
use crate::{workflow_identity, Tag};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use rcgen::{
    date_time_ymd, BasicConstraints, CertificateParams, CertifiedIssuer, CustomExtension,
    DistinguishedName, DnType, ExtendedKeyUsagePurpose, IsCa, KeyPair, PublicKeyData, SanType,
    SigningKey, PKCS_ECDSA_P256_SHA256,
};
use sha2::{Digest, Sha256};

/// 2030-06-01, inside every validity of [`Signing::release`].
pub const SIGNED_AT: i64 = 1_906_502_400;

/// How a file is signed; a test changes what it wants refused.
#[derive(Debug, Clone)]
pub struct Signing {
    /// The workflow the certificate names.
    pub identity: String,
    /// The intermediate's validity, in years.
    pub intermediate_years: (i32, i32),
    /// The signing certificate's validity, in years.
    pub leaf_years: (i32, i32),
    /// When the log recorded it, in seconds since 1970.
    pub signed_at: i64,
    /// Whether the certificate is for signing code.
    pub code_signing: bool,
    /// Whether the certificate is a certificate authority.
    pub leaf_is_ca: bool,
    /// Fulcio's extensions, as (last arc of the OID, text).
    pub extensions: Vec<(u64, String)>,
    /// Sign the certificate with an intermediate the trust does not hold.
    pub foreign_intermediate: bool,
}

impl Signing {
    /// As the release workflow of `repository` signs `version`.
    #[must_use]
    pub fn release(repository: &str, version: &str) -> Signing {
        Signing::tag(repository, &Tag::Release(version.into()))
    }

    /// As the release workflow of `repository` signs what `tag` releases.
    #[must_use]
    pub fn tag(repository: &str, tag: &Tag) -> Signing {
        Signing {
            identity: workflow_identity(repository, tag),
            intermediate_years: (2029, 2031),
            leaf_years: (2030, 2031),
            signed_at: SIGNED_AT,
            code_signing: true,
            leaf_is_ca: false,
            extensions: vec![
                (8, GITHUB_ACTIONS_ISSUER.into()),
                (12, format!("https://github.com/{repository}")),
                (14, format!("refs/tags/{tag}")),
                (20, "push".into()),
            ],
            foreign_intermediate: false,
        }
    }
}

fn utf8(text: &str) -> Vec<u8> {
    let mut der = vec![0x0c, u8::try_from(text.len()).unwrap()];
    der.extend_from_slice(text.as_bytes());
    der
}

fn key() -> KeyPair {
    KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256).unwrap()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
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

/// The bundle of `blob` signed as `signing` says, and the trust that holds
/// its made-up authorities.
///
/// # Panics
///
/// When a certificate cannot be made, which fails the test.
#[must_use]
pub fn sign(blob: &[u8], signing: &Signing) -> (Vec<u8>, Trust) {
    let root = CertifiedIssuer::self_signed(ca("test root", (2020, 2040)), key()).unwrap();
    let intermediate = CertifiedIssuer::signed_by(
        ca("test intermediate", signing.intermediate_years),
        key(),
        &root,
    )
    .unwrap();
    let foreign =
        CertifiedIssuer::self_signed(ca("test intermediate", (2020, 2040)), key()).unwrap();

    let mut leaf = CertificateParams::default();
    leaf.distinguished_name = DistinguishedName::new();
    leaf.not_before = date_time_ymd(signing.leaf_years.0, 1, 1);
    leaf.not_after = date_time_ymd(signing.leaf_years.1, 1, 1);
    leaf.subject_alt_names = vec![SanType::URI(signing.identity.as_str().try_into().unwrap())];
    leaf.extended_key_usages = vec![if signing.code_signing {
        ExtendedKeyUsagePurpose::CodeSigning
    } else {
        ExtendedKeyUsagePurpose::ServerAuth
    }];
    leaf.is_ca = if signing.leaf_is_ca {
        IsCa::Ca(BasicConstraints::Unconstrained)
    } else {
        IsCa::ExplicitNoCa
    };
    leaf.custom_extensions = signing
        .extensions
        .iter()
        .map(|(arc, text)| {
            CustomExtension::from_oid_content(&[1, 3, 6, 1, 4, 1, 57264, 1, *arc], utf8(text))
        })
        .collect();
    let leaf_key = key();
    let issuer = if signing.foreign_intermediate {
        &foreign
    } else {
        &intermediate
    };
    let leaf = leaf.signed_by(&leaf_key, issuer).unwrap();

    let signature = leaf_key.sign(blob).unwrap();
    let digest = Sha256::digest(blob);
    let body = serde_json::json!({
        "apiVersion": "0.0.1",
        "kind": "hashedrekord",
        "spec": {
            "data": { "hash": { "algorithm": "sha256", "value": hex(&digest) } },
            "signature": {
                "content": STANDARD.encode(&signature),
                "publicKey": { "content": STANDARD.encode(leaf.pem()) },
            },
        },
    });
    let body = STANDARD.encode(serde_json::to_vec(&body).unwrap());
    let rekor = key();
    let rekor_key = rekor.subject_public_key_info();
    let log_id = Sha256::digest(&rekor_key);
    let payload = format!(
        "{{\"body\":{},\"integratedTime\":{},\"logID\":\"{}\",\"logIndex\":1}}",
        serde_json::Value::String(body.clone()),
        signing.signed_at,
        hex(&log_id)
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
                "integratedTime": signing.signed_at.to_string(),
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
        rekor_key,
    };
    (serde_json::to_vec(&bundle).unwrap(), trust)
}
