//! Signed tokens (JWS compact serialization, [RFC 7515]) and their
//! signatures, checked against a provider's published keys.
//!
//! Only asymmetric algorithms are accepted, and only the ones listed in
//! [`Alg`]: `none` and the HMAC family are refused whatever the header
//! says, so a token cannot choose to be unsigned or to be checked with a
//! secret an attacker can guess. Keys come only from the provider's key
//! set; `jku`, `jwk`, `x5u` and `x5c` headers are never followed, and a
//! token with a `crit` header is refused.
//!
//! [RFC 7515]: https://www.rfc-editor.org/rfc/rfc7515

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use paapeos_core::identity::{Claims, Jwk, JwkSet};
use serde::Deserialize;

/// The most keys tried for a token that names none.
const MAX_CANDIDATES: usize = 16;
/// The longest token read, in bytes.
pub(crate) const MAX_TOKEN_LEN: usize = 16 * 1024;
/// The smallest RSA modulus accepted, in bits.
const MIN_RSA_BITS: u32 = 2048;

/// A signature algorithm paapeOS verifies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Alg {
    Rs256,
    Rs384,
    Rs512,
    Ps256,
    Ps384,
    Ps512,
    Es256,
    Es384,
    EdDsa,
}

impl Alg {
    /// The algorithm a JWS header names, when it is one paapeOS accepts.
    pub(crate) fn from_name(name: &str) -> Option<Alg> {
        Some(match name {
            "RS256" => Alg::Rs256,
            "RS384" => Alg::Rs384,
            "RS512" => Alg::Rs512,
            "PS256" => Alg::Ps256,
            "PS384" => Alg::Ps384,
            "PS512" => Alg::Ps512,
            "ES256" => Alg::Es256,
            "ES384" => Alg::Es384,
            "EdDSA" => Alg::EdDsa,
            _ => return None,
        })
    }

    fn name(self) -> &'static str {
        match self {
            Alg::Rs256 => "RS256",
            Alg::Rs384 => "RS384",
            Alg::Rs512 => "RS512",
            Alg::Ps256 => "PS256",
            Alg::Ps384 => "PS384",
            Alg::Ps512 => "PS512",
            Alg::Es256 => "ES256",
            Alg::Es384 => "ES384",
            Alg::EdDsa => "EdDSA",
        }
    }

    fn key_type(self) -> &'static str {
        match self {
            Alg::Rs256 | Alg::Rs384 | Alg::Rs512 | Alg::Ps256 | Alg::Ps384 | Alg::Ps512 => "RSA",
            Alg::Es256 | Alg::Es384 => "EC",
            Alg::EdDsa => "OKP",
        }
    }

    /// The bits of the hash the algorithm signs with, for `at_hash`.
    pub(crate) fn hash_bits(self) -> u16 {
        match self {
            Alg::Rs256 | Alg::Ps256 | Alg::Es256 => 256,
            Alg::Rs384 | Alg::Ps384 | Alg::Es384 => 384,
            Alg::Rs512 | Alg::Ps512 | Alg::EdDsa => 512,
        }
    }
}

/// Why a token was not accepted, before its claims are looked at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum JwsError {
    /// Not three base64url parts with a JSON header and payload.
    Malformed(String),
    /// `none`, an HMAC algorithm, or one paapeOS does not know.
    Algorithm(String),
    /// The header has `crit`, which paapeOS understands none of.
    Critical,
    /// No key in the set matches the token's `kid` and algorithm: the
    /// provider may have rolled its keys.
    UnknownKey,
    /// A key matched, and the signature is not its.
    BadSignature,
}

impl std::fmt::Display for JwsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            JwsError::Malformed(why) => write!(f, "the token is malformed: {why}"),
            JwsError::Algorithm(alg) => {
                write!(f, "the token is signed with {alg:?}, which is not accepted")
            }
            JwsError::Critical => f.write_str("the token has critical header parameters"),
            JwsError::UnknownKey => {
                f.write_str("no published key of the provider matches the token")
            }
            JwsError::BadSignature => f.write_str("the token's signature is not valid"),
        }
    }
}

#[derive(Deserialize)]
struct Header {
    alg: String,
    #[serde(default)]
    kid: Option<String>,
    #[serde(default)]
    typ: Option<String>,
    #[serde(default)]
    crit: Option<serde_json::Value>,
}

/// A token whose signature was checked.
#[derive(Debug, Clone)]
pub(crate) struct Verified {
    /// The algorithm it was signed with.
    pub(crate) alg: Alg,
    /// The `typ` header, when present.
    pub(crate) typ: Option<String>,
    /// Its claims.
    pub(crate) claims: Claims,
}

/// A token split into its parts, before any key is looked at.
pub(crate) struct Parsed<'a> {
    alg: Alg,
    kid: Option<String>,
    typ: Option<String>,
    signed: &'a str,
    signature: Vec<u8>,
    payload: Vec<u8>,
}

/// Splits `token` and reads its header. Refuses an unsigned token, an HMAC
/// or unknown algorithm and critical headers before any key is used.
pub(crate) fn parse(token: &str) -> Result<Parsed<'_>, JwsError> {
    if token.len() > MAX_TOKEN_LEN {
        return Err(JwsError::Malformed("too long".into()));
    }
    let mut parts = token.split('.');
    let (Some(header), Some(payload), Some(signature), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(JwsError::Malformed("not three parts".into()));
    };
    let decode = |part: &str, what: &str| {
        URL_SAFE_NO_PAD
            .decode(part)
            .map_err(|_| JwsError::Malformed(format!("the {what} is not base64url")))
    };
    let header_bytes = decode(header, "header")?;
    let header: Header = serde_json::from_slice(&header_bytes)
        .map_err(|_| JwsError::Malformed("the header is not a JSON object with alg".into()))?;
    let Some(alg) = Alg::from_name(&header.alg) else {
        return Err(JwsError::Algorithm(header.alg));
    };
    if header.crit.is_some() {
        return Err(JwsError::Critical);
    }
    let signature = decode(signature, "signature")?;
    if signature.is_empty() {
        return Err(JwsError::Algorithm("an empty signature".into()));
    }
    let payload = decode(payload, "payload")?;
    // What was signed: the header and the payload, as sent.
    let signed = &token[..token.rfind('.').unwrap_or_default()];
    Ok(Parsed {
        alg,
        kid: header.kid,
        typ: header.typ,
        signed,
        signature,
        payload,
    })
}

impl Parsed<'_> {
    /// Checks the signature with the keys of `set`, and reads the claims.
    pub(crate) fn verify(&self, set: &JwkSet) -> Result<Verified, JwsError> {
        let candidates: Vec<&Jwk> = set
            .keys
            .iter()
            .filter(|key| key.kty == self.alg.key_type())
            .filter(|key| key.usage.as_deref().is_none_or(|usage| usage == "sig"))
            .filter(|key| key.alg.as_deref().is_none_or(|alg| alg == self.alg.name()))
            .filter(|key| match (&self.kid, &key.kid) {
                (Some(wanted), Some(kid)) => wanted == kid,
                (Some(_), None) => false,
                (None, _) => true,
            })
            .take(MAX_CANDIDATES)
            .collect();
        if candidates.is_empty() {
            return Err(JwsError::UnknownKey);
        }
        let valid = candidates.iter().any(|key| {
            check(self.alg, key, self.signed.as_bytes(), &self.signature).unwrap_or(false)
        });
        if !valid {
            return Err(JwsError::BadSignature);
        }
        let claims: Claims = serde_json::from_slice(&self.payload)
            .map_err(|_| JwsError::Malformed("the payload is not a JSON object".into()))?;
        Ok(Verified {
            alg: self.alg,
            typ: self.typ.clone(),
            claims,
        })
    }
}

/// Whether `signature` is `key`'s signature of `message` with `alg`;
/// `None` when the key cannot be read.
fn check(alg: Alg, key: &Jwk, message: &[u8], signature: &[u8]) -> Option<bool> {
    use rsa::signature::Verifier;
    let b64 = |part: &Option<String>| part.as_deref().and_then(|p| URL_SAFE_NO_PAD.decode(p).ok());
    match alg.key_type() {
        "RSA" => {
            let n = b64(&key.n)?;
            let e = b64(&key.e)?;
            let public = rsa::PublicKey::new_with_size_limits(
                rsa::BoxedUint::from_be_slice_vartime(&n),
                rsa::BoxedUint::from_be_slice_vartime(&e),
                MIN_RSA_BITS as usize..=rsa::PublicKey::MAX_SIZE,
            )
            .ok()?;
            Some(match alg {
                Alg::Rs256 | Alg::Rs384 | Alg::Rs512 => {
                    let sig = rsa::pkcs1v15::Signature::try_from(signature).ok()?;
                    match alg {
                        Alg::Rs256 => rsa::pkcs1v15::VerifyingKey::<sha2::Sha256>::new(public)
                            .verify(message, &sig)
                            .is_ok(),
                        Alg::Rs384 => rsa::pkcs1v15::VerifyingKey::<sha2::Sha384>::new(public)
                            .verify(message, &sig)
                            .is_ok(),
                        _ => rsa::pkcs1v15::VerifyingKey::<sha2::Sha512>::new(public)
                            .verify(message, &sig)
                            .is_ok(),
                    }
                }
                _ => {
                    let sig = rsa::pss::Signature::try_from(signature).ok()?;
                    match alg {
                        Alg::Ps256 => rsa::pss::VerifyingKey::<sha2::Sha256>::new(public)
                            .verify(message, &sig)
                            .is_ok(),
                        Alg::Ps384 => rsa::pss::VerifyingKey::<sha2::Sha384>::new(public)
                            .verify(message, &sig)
                            .is_ok(),
                        _ => rsa::pss::VerifyingKey::<sha2::Sha512>::new(public)
                            .verify(message, &sig)
                            .is_ok(),
                    }
                }
            })
        }
        "EC" => {
            let x = b64(&key.x)?;
            let y = b64(&key.y)?;
            let mut point = vec![0x04];
            point.extend_from_slice(&x);
            point.extend_from_slice(&y);
            Some(match (alg, key.crv.as_deref()) {
                (Alg::Es256, Some("P-256")) if x.len() == 32 && y.len() == 32 => {
                    let key = p256::ecdsa::VerifyingKey::from_sec1_bytes(&point).ok()?;
                    let sig = p256::ecdsa::Signature::from_slice(signature).ok()?;
                    key.verify(message, &sig).is_ok()
                }
                (Alg::Es384, Some("P-384")) if x.len() == 48 && y.len() == 48 => {
                    let key = p384::ecdsa::VerifyingKey::from_sec1_bytes(&point).ok()?;
                    let sig = p384::ecdsa::Signature::from_slice(signature).ok()?;
                    key.verify(message, &sig).is_ok()
                }
                _ => false,
            })
        }
        _ => {
            if key.crv.as_deref() != Some("Ed25519") {
                return Some(false);
            }
            let x: [u8; 32] = b64(&key.x)?.try_into().ok()?;
            let key = ed25519_dalek::VerifyingKey::from_bytes(&x).ok()?;
            let sig = ed25519_dalek::Signature::from_slice(signature).ok()?;
            Some(key.verify_strict(message, &sig).is_ok())
        }
    }
}

/// The left half of the hash of `text` with the hash `alg` signs with,
/// base64url: what `at_hash` holds (OpenID Connect Core 3.1.3.6).
pub(crate) fn left_half_hash(alg: Alg, text: &str) -> String {
    use sha2::Digest;
    let full: Vec<u8> = match alg.hash_bits() {
        256 => sha2::Sha256::digest(text.as_bytes()).to_vec(),
        384 => sha2::Sha384::digest(text.as_bytes()).to_vec(),
        _ => sha2::Sha512::digest(text.as_bytes()).to_vec(),
    };
    URL_SAFE_NO_PAD.encode(&full[..full.len() / 2])
}

/// `bytes` as base64url without padding.
pub(crate) fn b64url(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}
