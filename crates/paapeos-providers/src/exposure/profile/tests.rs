//! What a device reads in a signed profile, for each kind of key, and what
//! is refused. `openssl` and macOS read one in `.github/live/reach/`.

use super::*;
use crate::exposure::tests::authority_params;
use rcgen::{date_time_ymd, CertificateParams, CertifiedIssuer, DnType, KeyPair};
use std::sync::atomic::{AtomicU32, Ordering};

/// 2026-02-01, inside the life of what [`leaf`] makes.
const NOW: u64 = 1_769_904_000;
const PROFILE: &[u8] = b"<plist>the house</plist>";

/// The two files of a signer, removed at the end.
struct Files(PathBuf);

impl Files {
    fn new(certificate: &str, key: &str) -> Files {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "paapeos-profile-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("chain.pem"), certificate).unwrap();
        std::fs::write(dir.join("key.pem"), key).unwrap();
        Files(dir)
    }

    fn signer(&self) -> PemSigner {
        PemSigner::new(self.0.join("chain.pem"), self.0.join("key.pem"))
    }

    async fn refusal(&self) -> String {
        self.signer()
            .sign(PROFILE, NOW)
            .await
            .unwrap_err()
            .to_string()
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn rsa_key() -> KeyPair {
    use rsa::pkcs8::{EncodePrivateKey, LineEnding};
    use rsa::Generate;
    let key = rsa::PrivateKey::generate();
    KeyPair::from_pem(&key.to_pkcs8_pem(LineEnding::LF).unwrap()).unwrap()
}

fn ec_key() -> KeyPair {
    KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).unwrap()
}

fn p384_key() -> KeyPair {
    KeyPair::generate_for(&rcgen::PKCS_ECDSA_P384_SHA384).unwrap()
}

/// The root, the authority under it, and what that one issues.
struct Authorities {
    root: CertifiedIssuer<'static, KeyPair>,
    middle: CertifiedIssuer<'static, KeyPair>,
}

fn authorities() -> Authorities {
    let root = CertifiedIssuer::self_signed(authority_params(None), ec_key()).unwrap();
    let mut params = authority_params(None);
    params
        .distinguished_name
        .push(DnType::CommonName, "Issuing authority");
    let middle = CertifiedIssuer::signed_by(params, ec_key(), &root).unwrap();
    Authorities { root, middle }
}

fn leaf_params() -> CertificateParams {
    let mut params = CertificateParams::new(vec!["home.example.org".to_string()]).unwrap();
    params
        .distinguished_name
        .push(DnType::CommonName, "home.example.org");
    params.not_before = date_time_ymd(2026, 1, 1);
    params.not_after = date_time_ymd(2026, 4, 1);
    params
}

/// The files of a certificate for `key`, with its whole chain, root included.
fn files(from: &Authorities, params: &CertificateParams, key: &KeyPair) -> Files {
    let leaf = params.signed_by(key, &from.middle).unwrap();
    let chain = format!("{}{}{}", leaf.pem(), from.middle.pem(), from.root.pem());
    Files::new(&chain, &key.serialize_pem())
}

fn value<'a>(attributes: &'a Attributes, oid: ObjectIdentifier) -> &'a Any {
    let found = attributes.iter().find(|a| a.oid == oid).unwrap();
    assert_eq!(found.values.len(), 1);
    found.values.iter().next().unwrap()
}

#[tokio::test]
async fn a_signed_profile_holds_the_profile_its_chain_and_a_signature_that_verifies() {
    let from = authorities();
    for (key, scheme, digest_oid) in [
        (rsa_key(), SignatureScheme::RSA_PKCS1_SHA256, SHA_256),
        (ec_key(), SignatureScheme::ECDSA_NISTP256_SHA256, SHA_256),
        (p384_key(), SignatureScheme::ECDSA_NISTP384_SHA384, SHA_384),
    ] {
        let files = files(&from, &leaf_params(), &key);
        let signed = files.signer().sign(PROFILE, NOW).await.unwrap();
        assert!(signed.by.subject.contains("home.example.org"));
        assert!(signed.by.issuer.contains("Issuing authority"));
        assert!(signed.by.not_after.unwrap() > NOW);

        let outer = ContentInfo::from_der(&signed.bytes).unwrap();
        assert_eq!(outer.content_type, SIGNED_DATA);
        let data: SignedData = outer.content.decode_as().unwrap();
        // The profile is inside, as it was.
        assert_eq!(data.encap_content_info.econtent_type, DATA);
        let inside: OctetString = data
            .encap_content_info
            .econtent
            .unwrap()
            .decode_as()
            .unwrap();
        assert_eq!(inside.as_bytes(), PROFILE);

        // The certificate and the authority that issued it; not the root.
        let sent: Vec<Vec<u8>> = data
            .certificates
            .unwrap()
            .0
            .iter()
            .map(|one| one.to_der().unwrap())
            .collect();
        assert_eq!(sent.len(), 2);
        assert!(sent.contains(&from.middle.der().to_vec()));
        assert!(!sent.contains(&from.root.der().to_vec()));

        // The signer is named, and its certificate is among those sent.
        assert_eq!(data.signer_infos.0.len(), 1);
        let signer = data.signer_infos.0.iter().next().unwrap();
        assert_eq!(signer.digest_alg.oid, digest_oid);
        let SignerIdentifier::IssuerAndSerialNumber(sid) = &signer.sid else {
            panic!("{:?}", signer.sid);
        };
        let certificate = sent
            .iter()
            .map(|der| Certificate::from_der(der).unwrap())
            .find(|c| c.tbs_certificate().serial_number() == &sid.serial_number)
            .unwrap();
        assert_eq!(certificate.tbs_certificate().issuer(), &sid.issuer);

        // The attributes say what was signed, and when.
        let attributes = signer.signed_attrs.as_ref().unwrap();
        assert_eq!(attributes.len(), 3);
        let kind: ObjectIdentifier = value(attributes, CONTENT_TYPE).decode_as().unwrap();
        assert_eq!(kind, DATA);
        let at: UtcTime = value(attributes, SIGNING_TIME).decode_as().unwrap();
        assert_eq!(at.to_unix_duration().as_secs(), NOW);
        let digest: OctetString = value(attributes, MESSAGE_DIGEST).decode_as().unwrap();
        let expected = if digest_oid == SHA_384 {
            Sha384::digest(PROFILE).to_vec()
        } else {
            Sha256::digest(PROFILE).to_vec()
        };
        assert_eq!(digest.as_bytes(), expected);

        // And the signature is the certificate's key's, over them.
        let public = certificate
            .tbs_certificate()
            .subject_public_key_info()
            .subject_public_key
            .raw_bytes();
        let message = attributes.to_der().unwrap();
        #[allow(deprecated)] // as in `served`: post-quantum is not needed here
        let known = rustls::crypto::ring::default_provider().signature_verification_algorithms;
        let (_, algorithms) = known.mapping.iter().find(|(s, _)| *s == scheme).unwrap();
        let verifies = |message: &[u8]| {
            algorithms.iter().any(|algorithm| {
                algorithm
                    .verify_signature(public, message, signer.signature.as_bytes())
                    .is_ok()
            })
        };
        assert!(verifies(&message), "{scheme:?}");
        assert!(!verifies(b"another"), "{scheme:?}");
    }
}

#[tokio::test]
async fn what_cannot_sign_is_refused_and_no_refusal_carries_the_key() {
    let from = authorities();
    let key = ec_key();
    let secret = key.serialize_pem();
    let line = secret.lines().nth(1).unwrap();
    let good = files(&from, &leaf_params(), &key);
    let chain = std::fs::read_to_string(good.0.join("chain.pem")).unwrap();
    assert!(good.signer().sign(PROFILE, NOW).await.is_ok());

    let mut ended = leaf_params();
    ended.not_after = date_time_ymd(2026, 1, 15);
    let mut early = leaf_params();
    early.not_before = date_time_ymd(2026, 3, 1);
    let ed25519 = KeyPair::generate_for(&rcgen::PKCS_ED25519).unwrap();
    let of_the_house = Files::new(&from.root.pem(), &from.root.key().serialize_pem());
    for (files, why) in [
        (
            Files::new(&chain, &ec_key().serialize_pem()),
            "another one's",
        ),
        (files(&from, &ended, &key), "has ended"),
        (files(&from, &early, &key), "not valid yet"),
        (of_the_house, "never with the authority's own"),
        (files(&from, &leaf_params(), &ed25519), "RSA or an ECDSA"),
        // The key's lines where no key begins, or in the other file.
        (Files::new(&chain, line), "no private key in it"),
        (
            Files::new(&chain, &format!("-----BEGIN {line}\n{line}")),
            "no private key",
        ),
        (
            Files::new(&chain, &secret.replace(line, "AAAA")),
            "not an RSA key",
        ),
        (
            Files::new(&format!("{chain}{secret}"), &secret),
            "holds a private key",
        ),
        (Files::new("", &secret), "no certificate in it"),
        (
            Files::new(&chain.replacen("MI", "AA", 1), &secret),
            "cannot be read",
        ),
    ] {
        let said = files.refusal().await;
        assert!(said.contains(why), "{why}: {said}");
        assert!(!said.contains(line), "{said}");
    }

    std::fs::remove_file(good.0.join("key.pem")).unwrap();
    assert!(good.refusal().await.contains("key.pem"));
}
