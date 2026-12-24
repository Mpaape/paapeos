//! Single sign-on against a fake provider that signs real tokens with real
//! keys, and the attacks it must survive: a wrong issuer, a wrong audience,
//! an expired token, a replayed state or nonce, an unsigned or HMAC token,
//! a key rollover, a mix-up, and a forged back-channel logout.

mod accounts;

use super::*;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use paapeos_core::async_trait;
use paapeos_core::identity::{Jwk, TokenResponse};
use paapeos_core::ports::ProviderResult;
use paapeos_store::MemoryStore;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::OnceLock;

pub(crate) const ISSUER: &str = "https://id.example.com/realms/lab";
const CLIENT: &str = "paapeos";
const NOW: u64 = 1_900_000_000;
/// Where the browser, or the provider, is.
const PLACE: &str = "192.0.2.10";

/// A hostile change to a token's claims, and what its refusal says.
type Case = (&'static str, Box<dyn Fn(&mut Value)>);

/// A signing key of the fake provider.
#[derive(Clone)]
enum Signer {
    Ed25519(&'static str, ed25519_dalek::SigningKey),
    P256(&'static str, p256::ecdsa::SigningKey),
    Rsa(&'static str, rsa::PrivateKey),
}

impl Signer {
    fn ed(kid: &'static str, seed: u8) -> Signer {
        Signer::Ed25519(kid, ed25519_dalek::SigningKey::from_bytes(&[seed; 32]))
    }

    fn p256(kid: &'static str) -> Signer {
        let key = p256::ecdsa::SigningKey::from_slice(&[7; 32]).expect("a valid scalar");
        Signer::P256(kid, key)
    }

    fn rsa(kid: &'static str) -> Signer {
        static KEY: OnceLock<rsa::PrivateKey> = OnceLock::new();
        let key = KEY.get_or_init(|| {
            use rsa::Generate;
            rsa::PrivateKey::generate()
        });
        Signer::Rsa(kid, key.clone())
    }

    fn alg(&self) -> &'static str {
        match self {
            Signer::Ed25519(..) => "EdDSA",
            Signer::P256(..) => "ES256",
            Signer::Rsa(..) => "RS256",
        }
    }

    fn jwk(&self) -> Jwk {
        let b64 = |bytes: &[u8]| URL_SAFE_NO_PAD.encode(bytes);
        let blank = |kty: &str, kid: &str| Jwk {
            kty: kty.to_string(),
            kid: Some(kid.to_string()),
            alg: None,
            usage: Some("sig".to_string()),
            n: None,
            e: None,
            crv: None,
            x: None,
            y: None,
        };
        match self {
            Signer::Ed25519(kid, key) => Jwk {
                crv: Some("Ed25519".into()),
                x: Some(b64(key.verifying_key().as_bytes())),
                ..blank("OKP", kid)
            },
            Signer::P256(kid, key) => {
                let point = key.verifying_key().to_sec1_point(false);
                let bytes = point.as_bytes();
                Jwk {
                    crv: Some("P-256".into()),
                    x: Some(b64(&bytes[1..33])),
                    y: Some(b64(&bytes[33..65])),
                    ..blank("EC", kid)
                }
            }
            Signer::Rsa(kid, key) => {
                use rsa::traits::PublicKeyParts;
                let public = key.to_public_key();
                Jwk {
                    n: Some(b64(&public.n_bytes())),
                    e: Some(b64(&public.e_bytes())),
                    alg: Some("RS256".into()),
                    ..blank("RSA", kid)
                }
            }
        }
    }

    fn kid(&self) -> &'static str {
        match self {
            Signer::Ed25519(kid, _) | Signer::P256(kid, _) | Signer::Rsa(kid, _) => kid,
        }
    }

    /// A token with `claims`, signed with this key.
    fn sign(&self, claims: &Value) -> String {
        self.sign_with_header(
            &json!({"alg": self.alg(), "kid": self.kid(), "typ": "JWT"}),
            claims,
        )
    }

    fn sign_with_header(&self, header: &Value, claims: &Value) -> String {
        use rsa::signature::{SignatureEncoding, Signer as _};
        let signed = format!(
            "{}.{}",
            URL_SAFE_NO_PAD.encode(header.to_string()),
            URL_SAFE_NO_PAD.encode(claims.to_string())
        );
        let signature: Vec<u8> = match self {
            Signer::Ed25519(_, key) => key.sign(signed.as_bytes()).to_bytes().to_vec(),
            Signer::P256(_, key) => {
                let signature: p256::ecdsa::Signature = key.sign(signed.as_bytes());
                signature.to_bytes().to_vec()
            }
            Signer::Rsa(_, key) => rsa::pkcs1v15::SigningKey::<sha2::Sha256>::new(key.clone())
                .sign(signed.as_bytes())
                .to_vec(),
        };
        format!("{signed}.{}", URL_SAFE_NO_PAD.encode(signature))
    }
}

/// The fake provider: it publishes the keys it is given, and answers a
/// code with the ID token the test prepared for it.
pub(crate) struct FakeProvider {
    metadata: Mutex<ProviderMetadata>,
    published: Mutex<Vec<Jwk>>,
    tokens: Mutex<HashMap<String, TokenResponse>>,
    exchanges: Mutex<Vec<CodeExchange>>,
    key_fetches: AtomicUsize,
    userinfo: Mutex<Option<Claims>>,
    metadata_fetches: AtomicUsize,
    /// Every request fails, as when the provider is down.
    down: AtomicBool,
    /// Every request takes a moment.
    slow: AtomicBool,
}

impl FakeProvider {
    fn new(keys: &[&Signer]) -> FakeProvider {
        FakeProvider {
            metadata: Mutex::new(ProviderMetadata {
                issuer: ISSUER.to_string(),
                authorization_endpoint: format!("{ISSUER}/protocol/auth"),
                token_endpoint: format!("{ISSUER}/protocol/token"),
                jwks_uri: format!("{ISSUER}/protocol/certs"),
                userinfo_endpoint: Some(format!("{ISSUER}/protocol/userinfo")),
                end_session_endpoint: Some(format!("{ISSUER}/protocol/logout")),
                code_challenge_methods_supported: Some(vec!["S256".into()]),
                id_token_signing_alg_values_supported: None,
                authorization_response_iss_parameter_supported: None,
                backchannel_logout_supported: Some(true),
                claims_supported: None,
            }),
            published: Mutex::new(keys.iter().map(|key| key.jwk()).collect()),
            tokens: Mutex::new(HashMap::new()),
            exchanges: Mutex::new(Vec::new()),
            key_fetches: AtomicUsize::new(0),
            userinfo: Mutex::new(None),
            metadata_fetches: AtomicUsize::new(0),
            down: AtomicBool::new(false),
            slow: AtomicBool::new(false),
        }
    }

    fn publish(&self, keys: &[&Signer]) {
        *lock(&self.published) = keys.iter().map(|key| key.jwk()).collect();
    }

    /// Slow or down, as set.
    async fn weather(&self) -> ProviderResult<()> {
        if self.slow.load(Ordering::SeqCst) {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        if self.down.load(Ordering::SeqCst) {
            return Err(ProviderError::Timeout(
                "identity provider: timed out".into(),
            ));
        }
        Ok(())
    }

    fn answer(&self, code: &str, id_token: String) {
        lock(&self.tokens).insert(
            code.to_string(),
            TokenResponse {
                id_token: Some(id_token),
                access_token: Some("access-token-for-userinfo".into()),
                token_type: Some("Bearer".into()),
            },
        );
    }
}

#[async_trait]
impl IdentityProvider for FakeProvider {
    async fn metadata(&self, issuer: &str) -> ProviderResult<ProviderMetadata> {
        assert_eq!(issuer, ISSUER);
        self.metadata_fetches.fetch_add(1, Ordering::SeqCst);
        self.weather().await?;
        Ok(lock(&self.metadata).clone())
    }

    async fn keys(&self, jwks_uri: &str) -> ProviderResult<JwkSet> {
        assert!(jwks_uri.ends_with("/certs"));
        self.key_fetches.fetch_add(1, Ordering::SeqCst);
        self.weather().await?;
        Ok(JwkSet {
            keys: lock(&self.published).clone(),
        })
    }

    async fn exchange(&self, request: &CodeExchange) -> ProviderResult<TokenResponse> {
        lock(&self.exchanges).push(request.clone());
        // A code works once, as at a real provider.
        lock(&self.tokens)
            .remove(&request.code)
            .ok_or_else(|| ProviderError::Unauthorized("invalid_grant".into()))
    }

    async fn userinfo(&self, _endpoint: &str, access_token: &str) -> ProviderResult<Claims> {
        assert_eq!(access_token, "access-token-for-userinfo");
        lock(&self.userinfo)
            .clone()
            .ok_or_else(|| ProviderError::NotFound("no userinfo".into()))
    }
}

fn config() -> SsoConfig {
    SsoConfig {
        issuer: ISSUER.to_string(),
        client_id: CLIENT.to_string(),
        client_secret: Some("client-secret-from-a-file".into()),
        redirect_uri: "https://paapeos.example.com/login/sso/callback".into(),
        post_logout_redirect_uri: "https://paapeos.example.com/login".into(),
        scopes: vec!["profile".into(), "groups".into()],
        name_claim: "preferred_username".into(),
        roles: RoleMapping {
            claim: "groups".into(),
            operator: vec!["lab-admins".into()],
            viewer: vec!["family".into()],
            member: Vec::new(),
        },
        userinfo: false,
        logout: true,
        reauthenticate_after: 7 * 24 * 3600,
        confirm: Confirm::Authentication,
    }
}

struct Lab {
    sso: Sso,
    provider: Arc<FakeProvider>,
    audit: Arc<MemoryStore>,
}

fn lab(keys: &[&Signer]) -> Lab {
    lab_with(config(), keys)
}

fn lab_with(config: SsoConfig, keys: &[&Signer]) -> Lab {
    let provider = Arc::new(FakeProvider::new(keys));
    let audit = Arc::new(MemoryStore::default());
    Lab {
        sso: Sso::new(config, provider.clone(), audit.clone(), audit.clone()),
        provider,
        audit,
    }
}

fn secrets(n: u8) -> Secrets {
    Secrets {
        state: format!("{n:02x}").repeat(32),
        nonce: format!("{:02x}", n.wrapping_add(100)).repeat(32),
        verifier: format!("{:02x}", n.wrapping_add(200)).repeat(32),
    }
}

/// The claims a good ID token for `nonce` has.
fn good_claims(nonce: &str) -> Value {
    json!({
        "iss": ISSUER,
        "aud": CLIENT,
        "sub": "f3a1c0de-0000-4000-8000-000000000001",
        "exp": NOW + 300,
        "iat": NOW,
        "nonce": nonce,
        "preferred_username": "alex",
        "groups": ["family", "lab-admins"],
        "sid": "provider-session-1",
    })
}

fn query_param(url: &str, name: &str) -> String {
    let query = url.split_once('?').unwrap().1;
    query
        .split('&')
        .find_map(|pair| pair.strip_prefix(&format!("{name}=")))
        .unwrap_or_default()
        .to_string()
}

/// Starts a sign-in with `secrets(n)`, lets the provider answer the code
/// with `token`, and comes back with the state the browser kept.
async fn round_trip(
    lab: &Lab,
    n: u8,
    token: impl FnOnce(&str) -> String,
) -> Result<SignedIn, SsoError> {
    let s = secrets(n);
    let started = lab
        .sso
        .begin(&s, "/infra".into(), true, PLACE, NOW)
        .await
        .unwrap();
    let nonce = query_param(&started.authorization_url, "nonce");
    let code = format!("code-{n}");
    lab.provider.answer(&code, token(&nonce));
    let callback = Callback {
        state: Some(s.state.clone()),
        code: Some(code),
        error: None,
        iss: Some(ISSUER.to_string()),
    };
    lab.sso
        .finish(&callback, Some(&s.state), PLACE, NOW + 5)
        .await
}

/// Comes back with the answer to the sign-in started with `s`, which the
/// provider answers with `token`.
async fn round_trip_with(
    lab: &Lab,
    s: &Secrets,
    token: impl FnOnce(&str) -> String,
) -> Result<SignedIn, SsoError> {
    // The nonce of a sign-in is its secret; the test made it.
    lab.provider.answer("code-again", token(&s.nonce));
    let callback = Callback {
        state: Some(s.state.clone()),
        code: Some("code-again".into()),
        error: None,
        iss: Some(ISSUER.to_string()),
    };
    lab.sso
        .finish(&callback, Some(&s.state), PLACE, NOW + 5)
        .await
}

async fn refused_with(lab: &Lab) -> Vec<String> {
    lab.audit
        .recent(500)
        .await
        .unwrap()
        .into_iter()
        .filter(|event| event.action == SIGN_IN_ACTION || event.action == LOGOUT_ACTION)
        .map(|event| match event.outcome {
            AuditOutcome::Refused(why) => why,
            other => other.slug().to_string(),
        })
        .collect()
}

fn token_refused(result: &Result<SignedIn, SsoError>, part: &str) {
    match result {
        Err(SsoError::Token(why)) => assert!(why.contains(part), "{why:?} lacks {part:?}"),
        other => panic!("expected a refused token ({part}), got {other:?}"),
    }
}

#[tokio::test]
async fn the_authorization_request_carries_pkce_state_and_nonce() {
    let key = Signer::ed("k1", 1);
    let lab = lab(&[&key]);
    let s = secrets(1);
    let started = lab
        .sso
        .begin(&s, "/".into(), false, PLACE, NOW)
        .await
        .unwrap();
    let url = &started.authorization_url;
    assert!(
        url.starts_with(&format!("{ISSUER}/protocol/auth?")),
        "{url}"
    );
    assert_eq!(query_param(url, "response_type"), "code");
    assert_eq!(query_param(url, "client_id"), CLIENT);
    assert_eq!(
        query_param(url, "redirect_uri"),
        "https%3A%2F%2Fpaapeos.example.com%2Flogin%2Fsso%2Fcallback"
    );
    assert_eq!(query_param(url, "scope"), "openid%20profile%20groups");
    assert_eq!(query_param(url, "state"), s.state);
    assert_eq!(query_param(url, "nonce"), s.nonce);
    assert_eq!(query_param(url, "code_challenge_method"), "S256");
    // RFC 7636 appendix B: BASE64URL(SHA256(verifier)).
    assert_eq!(
        query_param(url, "code_challenge"),
        URL_SAFE_NO_PAD.encode(Sha256::digest(s.verifier.as_bytes()))
    );
    assert!(!url.contains(&s.verifier), "the verifier never leaves");
}

#[tokio::test]
async fn a_good_sign_in_gives_the_mapped_role_and_an_origin_of_fingerprints() {
    for key in [Signer::ed("k1", 1), Signer::p256("k2"), Signer::rsa("k3")] {
        let lab = lab(&[&key]);
        let signed_in = round_trip(&lab, 1, |nonce| key.sign(&good_claims(nonce)))
            .await
            .unwrap_or_else(|error| panic!("{}: {error}", key.alg()));
        assert_eq!(signed_in.principal.name, "alex");
        assert_eq!(signed_in.principal.role, Role::Operator);
        assert_eq!(signed_in.next, "/infra");
        assert!(signed_in.remember);
        assert!(lab.sso.owns(&signed_in.origin));
        assert!(!signed_in.origin.contains("f3a1c0de"), "only fingerprints");
        assert_eq!(
            signed_in.origin.split(':').count(),
            6,
            "provider, role mapping, subject, time, session"
        );
        let exchange = lab.provider.exchanges.lock().unwrap()[0].clone();
        assert_eq!(exchange.code_verifier, secrets(1).verifier);
        assert_eq!(
            exchange.client_secret.as_deref(),
            Some("client-secret-from-a-file")
        );
        assert!(
            !format!("{exchange:?}").contains("client-secret"),
            "never in a log"
        );
    }
}

#[tokio::test]
async fn a_session_ends_when_the_owner_changes_who_gets_which_role() {
    let key = Signer::ed("k1", 1);
    let lab = lab(&[&key]);
    let signed_in = round_trip(&lab, 1, |nonce| key.sign(&good_claims(nonce)))
        .await
        .unwrap();
    assert_eq!(signed_in.principal.role, Role::Operator);
    let audit = Arc::new(MemoryStore::default());
    let with = |change: &dyn Fn(&mut SsoConfig)| {
        let mut config = config();
        change(&mut config);
        Sso::new(config, lab.provider.clone(), audit.clone(), audit.clone())
    };
    // The same mapping, written in another order: the session goes on.
    let same = with(&|config| {
        config.roles.operator = vec!["lab-admins".into(), "lab-admins".into()];
    });
    assert!(same.owns(&signed_in.origin));
    // Operators are no longer "lab-admins", or they become viewers, or the
    // role or the name comes from another claim: its sessions end.
    let changes: [&dyn Fn(&mut SsoConfig); 4] = [
        &|config| config.roles.operator.clear(),
        &|config| config.roles.viewer.push("lab-admins".into()),
        &|config| config.roles.claim = "roles".into(),
        &|config| config.name_claim = "email".into(),
    ];
    for change in changes {
        assert!(!with(change).owns(&signed_in.origin));
    }
}

#[tokio::test]
async fn one_sign_in_with_the_provider_is_trusted_for_a_while_only() {
    let key = Signer::ed("k1", 1);
    let lab = lab(&[&key]);
    let signed_in = round_trip(&lab, 1, |nonce| key.sign(&good_claims(nonce)))
        .await
        .unwrap();
    // round_trip comes back at NOW + 5.
    let until = NOW + 5 + config().reauthenticate_after;
    assert_eq!(lab.sso.still_trusted(&signed_in.origin, NOW + 5), Ok(()));
    assert_eq!(lab.sso.still_trusted(&signed_in.origin, until - 1), Ok(()));
    let over = lab.sso.still_trusted(&signed_in.origin, until).unwrap_err();
    assert!(over.contains("sign in with the provider again"), "{over}");
    // A session of another installation, or one written by hand, is not.
    assert!(lab.sso.still_trusted("token:0011", NOW).is_err());
    let unreadable = format!("{}x", signed_in.origin.rsplit_once(':').unwrap().0);
    assert!(lab.sso.still_trusted(&unreadable, NOW).is_err());
    // The back-channel logout still finds it.
    let header = json!({"alg": "EdDSA", "kid": "k1", "typ": "logout+jwt"});
    let token = key.sign_with_header(&header, &logout_claims());
    let target = lab
        .sso
        .logout_target(&token, PLACE, NOW + 10)
        .await
        .unwrap();
    assert!(target.matches(&signed_in.origin));
}

/// Starts a sign-in that asks the person to authenticate again, and comes
/// back with the token `token` gives for its nonce.
async fn fresh_round_trip(
    lab: &Lab,
    n: u8,
    token: impl FnOnce(&str) -> String,
) -> (String, Result<SignedIn, SsoError>) {
    let s = secrets(n);
    let started = lab
        .sso
        .begin_fresh(&s, "/device".into(), false, PLACE, NOW)
        .await
        .unwrap();
    let url = started.authorization_url;
    (url, round_trip_with(lab, &s, token).await)
}

#[tokio::test]
async fn only_a_sign_in_where_the_person_authenticated_again_is_fresh() {
    let key = Signer::ed("k1", 1);
    let lab = lab(&[&key]);
    let with_auth_time = |at: Option<u64>| {
        let key = key.clone();
        move |nonce: &str| {
            let mut claims = good_claims(nonce);
            if let Some(at) = at {
                claims["auth_time"] = json!(at);
            }
            key.sign(&claims)
        }
    };
    // An ordinary sign-in asks nothing more of the provider...
    let started = lab
        .sso
        .begin(&secrets(1), "/".into(), false, PLACE, NOW)
        .await
        .unwrap();
    assert!(!started.authorization_url.contains("prompt="));
    assert!(!started.authorization_url.contains("max_age="));
    // ...and a provider session that was still open does not make it fresh:
    // no auth_time, or one from before this sign-in.
    for at in [None, Some(NOW - 3600)] {
        let signed_in = round_trip(&lab, 2, with_auth_time(at)).await.unwrap();
        assert!(!lab.sso.fresh(&signed_in.origin, NOW + 5), "{at:?}");
    }
    // A password typed during the sign-in makes it fresh, for five minutes.
    let signed_in = round_trip(&lab, 3, with_auth_time(Some(NOW + 2)))
        .await
        .unwrap();
    assert!(lab.sso.fresh(&signed_in.origin, NOW + 5));
    assert!(!lab.sso.fresh(&signed_in.origin, NOW + 5 + FRESH_FOR));
    assert_eq!(lab.sso.still_trusted(&signed_in.origin, NOW + 5), Ok(()));

    // Asking for it: prompt=login and max_age=0, and an answer whose
    // auth_time is not within this sign-in is refused.
    let (url, result) = fresh_round_trip(&lab, 4, with_auth_time(Some(NOW + 3))).await;
    assert_eq!(query_param(&url, "prompt"), "login");
    assert_eq!(query_param(&url, "max_age"), "0");
    let signed_in = result.unwrap();
    assert!(lab.sso.fresh(&signed_in.origin, NOW + 5));
    for at in [None, Some(NOW - 3600)] {
        let (_, result) = fresh_round_trip(&lab, 5, with_auth_time(at)).await;
        token_refused(&result, "did not ask for the password again");
    }
    // A fresh mark written by hand on another installation's origin, or
    // on a token's, is not fresh here.
    assert!(!lab.sso.fresh("token:0011", NOW));
}

#[tokio::test]
async fn roles_come_from_the_claim_and_the_default_is_deny() {
    let key = Signer::ed("k1", 1);
    let lab = lab(&[&key]);
    let with_groups = |groups: Value| {
        let key = key.clone();
        move |nonce: &str| {
            let mut claims = good_claims(nonce);
            claims["groups"] = groups;
            key.sign(&claims)
        }
    };
    let viewer = round_trip(&lab, 1, with_groups(json!(["family"])))
        .await
        .unwrap();
    assert_eq!(viewer.principal.role, Role::Viewer);
    let single = round_trip(&lab, 2, with_groups(json!("lab-admins")))
        .await
        .unwrap();
    assert_eq!(single.principal.role, Role::Operator);
    for (n, groups) in [
        (3, json!(["guests"])),
        (4, json!([])),
        (5, json!(null)),
        (6, json!({"lab-admins": true})),
    ] {
        match round_trip(&lab, n, with_groups(groups.clone())).await {
            Err(SsoError::NotAllowed(why)) => assert!(why.contains("alex"), "{why}"),
            other => panic!("{groups}: {other:?}"),
        }
    }
    let audited = refused_with(&lab).await;
    assert_eq!(audited.len(), 4, "{audited:?}");
}

#[test]
fn a_nested_claim_is_read_by_its_path_and_a_dotted_name_first() {
    let mapping = RoleMapping {
        claim: "realm_access.roles".into(),
        operator: vec!["admin".into()],
        viewer: vec![],
        member: vec![],
    };
    let nested: Claims =
        serde_json::from_value(json!({"realm_access": {"roles": ["admin"]}})).unwrap();
    assert_eq!(mapping.role(&nested), Some(Role::Operator));
    let mapping = RoleMapping {
        claim: "https://example.com/groups".into(),
        operator: vec![],
        viewer: vec!["family".into()],
        member: vec![],
    };
    let namespaced: Claims =
        serde_json::from_value(json!({"https://example.com/groups": ["family"]})).unwrap();
    assert_eq!(mapping.role(&namespaced), Some(Role::Viewer));
}

#[tokio::test]
async fn a_token_from_another_issuer_or_for_another_client_is_refused() {
    let key = Signer::ed("k1", 1);
    let lab = lab(&[&key]);
    let cases: Vec<Case> = vec![
        (
            "issued by",
            Box::new(|c| c["iss"] = json!("https://evil.example.com")),
        ),
        (
            "names no issuer",
            Box::new(|c| {
                c.as_object_mut().unwrap().remove("iss");
            }),
        ),
        (
            "another client (aud)",
            Box::new(|c| c["aud"] = json!("someone-else")),
        ),
        (
            "another client (aud)",
            Box::new(|c| c["aud"] = json!(["someone-else"])),
        ),
        (
            "no authorized party",
            Box::new(|c| c["aud"] = json!([CLIENT, "someone-else"])),
        ),
        (
            "another client (azp)",
            Box::new(|c| {
                c["aud"] = json!([CLIENT, "x"]);
                c["azp"] = json!("x");
            }),
        ),
        ("no valid subject", Box::new(|c| c["sub"] = json!(""))),
    ];
    for (n, (part, change)) in cases.into_iter().enumerate() {
        let result = round_trip(&lab, n as u8 + 1, |nonce| {
            let mut claims = good_claims(nonce);
            change(&mut claims);
            key.sign(&claims)
        })
        .await;
        token_refused(&result, part);
    }
    // Several audiences with this client as the authorized party is fine.
    let fine = round_trip(&lab, 50, |nonce| {
        let mut claims = good_claims(nonce);
        claims["aud"] = json!([CLIENT, "x"]);
        claims["azp"] = json!(CLIENT);
        key.sign(&claims)
    })
    .await;
    assert!(fine.is_ok(), "{fine:?}");
}

#[tokio::test]
async fn an_expired_or_future_token_is_refused_within_a_minute_of_leeway() {
    let key = Signer::ed("k1", 1);
    let lab = lab(&[&key]);
    let with = |field: &'static str, value: u64| {
        let key = key.clone();
        move |nonce: &str| {
            let mut claims = good_claims(nonce);
            claims[field] = json!(value);
            key.sign(&claims)
        }
    };
    // The callback arrives at NOW + 5.
    token_refused(&round_trip(&lab, 1, with("exp", NOW - 60)).await, "expired");
    assert!(
        round_trip(&lab, 2, with("exp", NOW - 50)).await.is_ok(),
        "leeway"
    );
    token_refused(&round_trip(&lab, 3, with("iat", NOW + 70)).await, "future");
    let no_exp = round_trip(&lab, 4, |nonce| {
        let mut claims = good_claims(nonce);
        claims.as_object_mut().unwrap().remove("exp");
        key.sign(&claims)
    })
    .await;
    token_refused(&no_exp, "no expiry");
    // nbf (RFC 7519, 4.1.5): not valid before, with the same leeway.
    token_refused(&round_trip(&lab, 5, with("nbf", NOW + 3600)).await, "nbf");
    token_refused(&round_trip(&lab, 6, with("nbf", NOW + 70)).await, "nbf");
    assert!(
        round_trip(&lab, 7, with("nbf", NOW + 60)).await.is_ok(),
        "nbf within the leeway"
    );
    let text_nbf = round_trip(&lab, 8, |nonce| {
        let mut claims = good_claims(nonce);
        claims["nbf"] = json!("soon");
        key.sign(&claims)
    })
    .await;
    token_refused(&text_nbf, "nbf");
}

#[tokio::test]
async fn a_replayed_state_a_foreign_nonce_and_another_browser_are_refused() {
    let key = Signer::ed("k1", 1);
    let lab = lab(&[&key]);
    // A token minted for another sign-in (another nonce) is refused.
    let foreign = round_trip(&lab, 1, |_| {
        key.sign(&good_claims("a-nonce-from-elsewhere"))
    })
    .await;
    token_refused(&foreign, "nonce");
    let missing = round_trip(&lab, 2, |nonce| {
        let _ = nonce;
        let mut claims = good_claims("");
        claims.as_object_mut().unwrap().remove("nonce");
        key.sign(&claims)
    })
    .await;
    token_refused(&missing, "no nonce");

    // A good sign-in, then the same answer again: the state is used up.
    let s = secrets(3);
    let started = lab
        .sso
        .begin(&s, "/".into(), false, PLACE, NOW)
        .await
        .unwrap();
    let nonce = query_param(&started.authorization_url, "nonce");
    let token = key.sign(&good_claims(&nonce));
    lab.provider.answer("code-3", token.clone());
    let callback = Callback {
        state: Some(s.state.clone()),
        code: Some("code-3".into()),
        ..Callback::default()
    };
    lab.sso
        .finish(&callback, Some(&s.state), PLACE, NOW + 1)
        .await
        .unwrap();
    lab.provider.answer("code-3", token.clone());
    let replay = lab
        .sso
        .finish(&callback, Some(&s.state), PLACE, NOW + 2)
        .await;
    assert!(matches!(replay, Err(SsoError::State(_))), "{replay:?}");

    // The same token with the same nonce, in a new sign-in: a new nonce.
    let again = round_trip(&lab, 4, |_| token.clone()).await;
    token_refused(&again, "nonce");

    // An answer carried to another browser (login CSRF), or with no state.
    let s = secrets(5);
    let started = lab
        .sso
        .begin(&s, "/".into(), false, PLACE, NOW)
        .await
        .unwrap();
    let nonce = query_param(&started.authorization_url, "nonce");
    lab.provider
        .answer("code-5", key.sign(&good_claims(&nonce)));
    let callback = Callback {
        state: Some(s.state.clone()),
        code: Some("code-5".into()),
        ..Callback::default()
    };
    let elsewhere = lab
        .sso
        .finish(&callback, Some("another-browsers-state"), PLACE, NOW + 1)
        .await;
    assert!(
        matches!(elsewhere, Err(SsoError::State(ref why)) if why.contains("another browser")),
        "{elsewhere:?}"
    );
    let none = lab.sso.finish(&callback, None, PLACE, NOW + 1).await;
    assert!(
        matches!(none, Err(SsoError::State(_))),
        "used up by the attempt: {none:?}"
    );
    let stateless = lab
        .sso
        .finish(
            &Callback {
                code: Some("x".into()),
                ..Callback::default()
            },
            None,
            PLACE,
            NOW,
        )
        .await;
    assert!(matches!(stateless, Err(SsoError::State(_))));
}

#[tokio::test]
async fn a_sign_in_left_for_more_than_ten_minutes_is_refused() {
    let key = Signer::ed("k1", 1);
    let lab = lab(&[&key]);
    let s = secrets(1);
    let started = lab
        .sso
        .begin(&s, "/".into(), false, PLACE, NOW)
        .await
        .unwrap();
    let nonce = query_param(&started.authorization_url, "nonce");
    lab.provider.answer("code", key.sign(&good_claims(&nonce)));
    let callback = Callback {
        state: Some(s.state.clone()),
        code: Some("code".into()),
        ..Callback::default()
    };
    let late = lab
        .sso
        .finish(&callback, Some(&s.state), PLACE, NOW + PENDING_FOR)
        .await;
    assert!(
        matches!(late, Err(SsoError::State(ref why)) if why.contains("ten minutes")),
        "{late:?}"
    );
}

#[tokio::test]
async fn unsigned_hmac_and_tampered_tokens_are_refused() {
    let key = Signer::ed("k1", 1);
    let lab = lab(&[&key]);
    let b64 = |value: &Value| URL_SAFE_NO_PAD.encode(value.to_string());
    let unsigned = |nonce: &str| {
        format!(
            "{}.{}.",
            b64(&json!({"alg": "none"})),
            b64(&good_claims(nonce))
        )
    };
    let result = round_trip(&lab, 1, unsigned).await;
    token_refused(&result, "\"none\"");
    // alg none with a signature part that is not empty.
    let result = round_trip(&lab, 2, |nonce| {
        format!(
            "{}.{}.AAAA",
            b64(&json!({"alg": "None"})),
            b64(&good_claims(nonce))
        )
    })
    .await;
    token_refused(&result, "not accepted");
    // HS256 "signed" with the public key as the secret (key confusion).
    let result = round_trip(&lab, 3, |nonce| {
        format!(
            "{}.{}.c2ln",
            b64(&json!({"alg": "HS256", "kid": "k1"})),
            b64(&good_claims(nonce))
        )
    })
    .await;
    token_refused(&result, "HS256");
    // A header that asks for an extension paapeOS does not know.
    let result = round_trip(&lab, 4, |nonce| {
        key.sign_with_header(
            &json!({"alg": "EdDSA", "kid": "k1", "crit": ["exp"]}),
            &good_claims(nonce),
        )
    })
    .await;
    token_refused(&result, "critical");
    // A key carried in the header is never trusted.
    let attacker = Signer::ed("k1", 99);
    let result = round_trip(&lab, 5, |nonce| {
        let jwk = serde_json::to_value(attacker.jwk()).unwrap();
        attacker.sign_with_header(
            &json!({"alg": "EdDSA", "kid": "k1", "jwk": jwk, "jku": "https://evil.example.com/keys"}),
            &good_claims(nonce),
        )
    })
    .await;
    token_refused(&result, "signature");
    // The payload changed after signing.
    let result = round_trip(&lab, 6, |nonce| {
        let token = key.sign(&good_claims(nonce));
        let parts: Vec<&str> = token.split('.').collect();
        let mut claims = good_claims(nonce);
        claims["groups"] = json!(["lab-admins"]);
        claims["preferred_username"] = json!("mallory");
        format!("{}.{}.{}", parts[0], b64(&claims), parts[2])
    })
    .await;
    token_refused(&result, "signature");
    for junk in ["", "a.b", "a.b.c.d", "!!.??.**"] {
        let result = round_trip(&lab, 7, |_| junk.to_string()).await;
        token_refused(&result, "malformed");
    }
}

#[tokio::test]
async fn a_key_rollover_is_followed_and_unknown_keys_do_not_flood_the_provider() {
    let old = Signer::ed("2026-11", 1);
    let new = Signer::p256("2026-12");
    let lab = lab(&[&old]);
    round_trip(&lab, 1, |nonce| old.sign(&good_claims(nonce)))
        .await
        .unwrap();
    assert_eq!(lab.provider.key_fetches.load(Ordering::SeqCst), 1, "cached");
    round_trip(&lab, 2, |nonce| old.sign(&good_claims(nonce)))
        .await
        .unwrap();
    assert_eq!(
        lab.provider.key_fetches.load(Ordering::SeqCst),
        1,
        "still cached"
    );

    // The provider publishes a new key and signs with it: one more fetch.
    lab.provider.publish(&[&old, &new]);
    round_trip(&lab, 3, |nonce| new.sign(&good_claims(nonce)))
        .await
        .unwrap();
    assert_eq!(lab.provider.key_fetches.load(Ordering::SeqCst), 2);

    // The old key is withdrawn: tokens it signs no longer pass once the
    // set is fetched again; an unknown key id fetches at most once a minute.
    lab.provider.publish(&[&new]);
    let stranger = Signer::ed("nobody-knows", 5);
    let result = round_trip(&lab, 4, |nonce| stranger.sign(&good_claims(nonce))).await;
    token_refused(&result, "no published key");
    let result = round_trip(&lab, 5, |nonce| stranger.sign(&good_claims(nonce))).await;
    token_refused(&result, "no published key");
    assert_eq!(
        lab.provider.key_fetches.load(Ordering::SeqCst),
        2,
        "no new fetch within a minute"
    );
    // A minute later, an unknown key id fetches the set again, and the
    // withdrawn key is gone with it.
    let later = NOW + KEYS_REFRESH_EVERY + 5;
    let attempt = |n: u8, signer: Signer| {
        let lab = &lab;
        async move {
            let s = secrets(n);
            let started = lab
                .sso
                .begin(&s, "/".into(), false, PLACE, later)
                .await
                .unwrap();
            let nonce = query_param(&started.authorization_url, "nonce");
            let mut claims = good_claims(&nonce);
            claims["exp"] = json!(later + 300);
            let code = format!("late-{n}");
            lab.provider.answer(&code, signer.sign(&claims));
            let callback = Callback {
                state: Some(s.state.clone()),
                code: Some(code),
                ..Callback::default()
            };
            lab.sso
                .finish(&callback, Some(&s.state), PLACE, later)
                .await
        }
    };
    token_refused(&attempt(6, stranger.clone()).await, "no published key");
    assert_eq!(lab.provider.key_fetches.load(Ordering::SeqCst), 3);
    token_refused(&attempt(7, old.clone()).await, "no published key");
    assert!(attempt(8, new.clone()).await.is_ok());
    assert_eq!(lab.provider.key_fetches.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn mix_up_answers_naming_another_issuer_are_refused() {
    let key = Signer::ed("k1", 1);
    let lab = lab(&[&key]);
    let s = secrets(1);
    let started = lab
        .sso
        .begin(&s, "/".into(), false, PLACE, NOW)
        .await
        .unwrap();
    let nonce = query_param(&started.authorization_url, "nonce");
    lab.provider.answer("code", key.sign(&good_claims(&nonce)));
    let callback = Callback {
        state: Some(s.state.clone()),
        code: Some("code".into()),
        iss: Some("https://other-provider.example.com".into()),
        ..Callback::default()
    };
    let result = lab
        .sso
        .finish(&callback, Some(&s.state), PLACE, NOW + 1)
        .await;
    assert!(
        matches!(result, Err(SsoError::Refused(ref why)) if why.contains("not the configured")),
        "{result:?}"
    );
    assert!(
        lab.provider.exchanges.lock().unwrap().is_empty(),
        "the code never reached a token endpoint"
    );

    // A provider that promises iss must send it.
    lab.provider
        .metadata
        .lock()
        .unwrap()
        .authorization_response_iss_parameter_supported = Some(true);
    let lab2 = Lab {
        sso: Sso::new(
            config(),
            lab.provider.clone(),
            lab.audit.clone(),
            lab.audit.clone(),
        ),
        provider: lab.provider.clone(),
        audit: lab.audit.clone(),
    };
    let s = secrets(2);
    lab2.sso
        .begin(&s, "/".into(), false, PLACE, NOW)
        .await
        .unwrap();
    let callback = Callback {
        state: Some(s.state.clone()),
        code: Some("code".into()),
        ..Callback::default()
    };
    let result = lab2
        .sso
        .finish(&callback, Some(&s.state), PLACE, NOW + 1)
        .await;
    assert!(
        matches!(result, Err(SsoError::Refused(ref why)) if why.contains("does not name")),
        "{result:?}"
    );
}

#[tokio::test]
async fn a_provider_whose_metadata_names_another_issuer_or_plain_http_is_refused() {
    let key = Signer::ed("k1", 1);
    let lab = lab(&[&key]);
    lab.provider.metadata.lock().unwrap().issuer = "https://evil.example.com".into();
    let result = lab
        .sso
        .begin(&secrets(1), "/".into(), false, PLACE, NOW)
        .await;
    assert!(
        matches!(result, Err(SsoError::Config(ref why)) if why.contains("must match")),
        "{result:?}"
    );

    let lab = self::lab(&[&key]);
    lab.provider.metadata.lock().unwrap().token_endpoint = "http://id.example.com/token".into();
    let result = lab
        .sso
        .begin(&secrets(1), "/".into(), false, PLACE, NOW)
        .await;
    assert!(
        matches!(result, Err(SsoError::Config(ref why)) if why.contains("https")),
        "{result:?}"
    );

    let lab = self::lab(&[&key]);
    lab.provider
        .metadata
        .lock()
        .unwrap()
        .code_challenge_methods_supported = Some(vec!["plain".into()]);
    let result = lab
        .sso
        .begin(&secrets(1), "/".into(), false, PLACE, NOW)
        .await;
    assert!(
        matches!(result, Err(SsoError::Config(ref why)) if why.contains("S256")),
        "{result:?}"
    );
}

#[tokio::test]
async fn a_provider_that_is_down_is_not_asked_again_by_every_request() {
    let key = Signer::ed("k1", 1);
    let lab = lab(&[&key]);
    let fetches = || lab.provider.metadata_fetches.load(Ordering::SeqCst);
    lab.provider.down.store(true, Ordering::SeqCst);
    for later in 0..5 {
        let result = lab.sso.metadata(NOW + later).await;
        assert!(matches!(result, Err(SsoError::Provider(_))), "{result:?}");
    }
    assert_eq!(fetches(), 1, "a failure is remembered for a while");
    lab.provider.down.store(false, Ordering::SeqCst);
    assert!(lab.sso.metadata(NOW + RETRY_AFTER - 1).await.is_err());
    assert_eq!(fetches(), 1);
    assert!(lab.sso.metadata(NOW + RETRY_AFTER).await.is_ok());
    assert_eq!(fetches(), 2, "and asked again after it");

    // Requests that arrive while the provider is being asked wait for that
    // one answer.
    let lab = self::lab(&[&key]);
    lab.provider.slow.store(true, Ordering::SeqCst);
    let all = futures::future::join_all((0..8).map(|_| lab.sso.metadata(NOW))).await;
    assert!(all.iter().all(Result::is_ok));
    assert_eq!(lab.provider.metadata_fetches.load(Ordering::SeqCst), 1);

    // The keys too, once their cache is old and the provider is down.
    let lab = self::lab(&[&key]);
    let metadata = lab.sso.metadata(NOW).await.unwrap();
    lab.sso.key_set(&metadata, NOW, false).await.unwrap();
    let key_fetches = || lab.provider.key_fetches.load(Ordering::SeqCst);
    assert_eq!(key_fetches(), 1);
    lab.provider.down.store(true, Ordering::SeqCst);
    let later = NOW + CACHE_FOR;
    for again in 0..5 {
        assert!(lab
            .sso
            .key_set(&metadata, later + again, false)
            .await
            .is_err());
    }
    assert_eq!(key_fetches(), 2, "one failed fetch, remembered");
    lab.provider.down.store(false, Ordering::SeqCst);
    assert!(lab
        .sso
        .key_set(&metadata, later + RETRY_AFTER, false)
        .await
        .is_ok());
    assert_eq!(key_fetches(), 3);
}

#[test]
fn plain_http_is_only_for_a_provider_on_this_machine() {
    let local = "http://127.0.0.1:5556/dex";
    assert!(secure("https://id.example.com/token", local));
    assert!(secure("http://127.0.0.1:5556/dex/token", local));
    assert!(secure("http://localhost/token", "http://localhost:8080"));
    assert!(secure("http://[::1]:9000/keys", local));
    // An http issuer on this machine does not make every http address safe:
    // the code, the verifier and the client secret would cross the network.
    assert!(!secure("http://192.0.2.5/token", local));
    assert!(!secure("http://id.example.com/token", local));
    assert!(!secure("http://127.0.0.1@id.example.com/token", local));
    assert!(!secure("http://127.0.0.1.example.com/token", local));
    assert!(!secure("http://[::1].example.com/token", local));
    // And an https issuer never accepts http.
    assert!(!secure("http://127.0.0.1/token", ISSUER));
}

#[tokio::test]
async fn the_provider_saying_no_is_refused_and_audited() {
    let key = Signer::ed("k1", 1);
    let lab = lab(&[&key]);
    let s = secrets(1);
    lab.sso
        .begin(&s, "/".into(), false, PLACE, NOW)
        .await
        .unwrap();
    let callback = Callback {
        state: Some(s.state.clone()),
        error: Some("access_denied<script>".into()),
        ..Callback::default()
    };
    let result = lab
        .sso
        .finish(&callback, Some(&s.state), PLACE, NOW + 1)
        .await;
    assert_eq!(result, Err(SsoError::Refused("access_deniedscript".into())));
    assert_eq!(refused_with(&lab).await.len(), 1);
}

#[tokio::test]
async fn at_hash_must_match_and_userinfo_must_be_about_the_same_person() {
    let key = Signer::ed("k1", 1);
    let lab = lab(&[&key]);
    let result = round_trip(&lab, 1, |nonce| {
        let mut claims = good_claims(nonce);
        claims["at_hash"] = json!("not-the-hash");
        key.sign(&claims)
    })
    .await;
    token_refused(&result, "at_hash");
    let result = round_trip(&lab, 2, |nonce| {
        let mut claims = good_claims(nonce);
        claims["at_hash"] = json!(jws::left_half_hash(
            jws::Alg::EdDsa,
            "access-token-for-userinfo"
        ));
        key.sign(&claims)
    })
    .await;
    assert!(result.is_ok(), "{result:?}");

    let mut config = config();
    config.userinfo = true;
    let lab = lab_with(config, &[&key]);
    let no_groups = |nonce: &str| {
        let mut claims = good_claims(nonce);
        claims.as_object_mut().unwrap().remove("groups");
        key.sign(&claims)
    };
    *lab.provider.userinfo.lock().unwrap() = Some(
        serde_json::from_value(
            json!({"sub": "f3a1c0de-0000-4000-8000-000000000001", "groups": ["family"]}),
        )
        .unwrap(),
    );
    let viewer = round_trip(&lab, 1, no_groups).await.unwrap();
    assert_eq!(viewer.principal.role, Role::Viewer, "groups from userinfo");
    *lab.provider.userinfo.lock().unwrap() = Some(
        serde_json::from_value(json!({"sub": "someone-else", "groups": ["lab-admins"]})).unwrap(),
    );
    token_refused(&round_trip(&lab, 2, no_groups).await, "another subject");
}

#[tokio::test]
async fn a_name_that_is_not_plain_becomes_a_fingerprint_of_the_subject() {
    let key = Signer::ed("k1", 1);
    let lab = lab(&[&key]);
    let odd = round_trip(&lab, 1, |nonce| {
        let mut claims = good_claims(nonce);
        claims["preferred_username"] = json!("Alex <admin>; drop");
        key.sign(&claims)
    })
    .await
    .unwrap();
    assert!(
        odd.principal.name.starts_with("sso-"),
        "{}",
        odd.principal.name
    );
    assert_eq!(odd.principal.name.len(), 16);
}

#[tokio::test]
async fn a_name_belongs_to_the_first_subject_that_signs_in_with_it() {
    let key = Signer::ed("k1", 1);
    let lab = lab(&[&key]);
    let as_subject = |sub: &'static str, name: String| {
        let key = key.clone();
        move |nonce: &str| {
            let mut claims = good_claims(nonce);
            claims["sub"] = json!(sub);
            claims["preferred_username"] = json!(name);
            key.sign(&claims)
        }
    };
    let alex = round_trip(&lab, 1, as_subject("subject-of-alex", "alex".into()))
        .await
        .unwrap();
    assert_eq!(alex.principal.name, "alex");
    // Someone else renames themselves "alex" at the provider: they get a
    // name of their own, not alex's sessions, notifications or limits.
    let mallory = round_trip(&lab, 2, as_subject("subject-of-mallory", "alex".into()))
        .await
        .unwrap();
    assert_eq!(mallory.principal.name, fallback_name("subject-of-mallory"));
    assert_ne!(mallory.principal.name, alex.principal.name);
    // Alex keeps the name, and may hold more than one.
    let again = round_trip(&lab, 3, as_subject("subject-of-alex", "alex".into()))
        .await
        .unwrap();
    assert_eq!(again.principal.name, "alex");
    let renamed = round_trip(&lab, 4, as_subject("subject-of-alex", "alex2".into()))
        .await
        .unwrap();
    assert_eq!(renamed.principal.name, "alex2");
    // Nobody can claim another person's fallback name, nor any `sso-` one.
    let copy = round_trip(
        &lab,
        5,
        as_subject("subject-of-eve", fallback_name("subject-of-mallory")),
    )
    .await
    .unwrap();
    assert_eq!(copy.principal.name, fallback_name("subject-of-eve"));
    // The binding survives a new instance over the same store (a restart).
    let restarted = Lab {
        sso: Sso::new(
            config(),
            lab.provider.clone(),
            lab.audit.clone(),
            lab.audit.clone(),
        ),
        provider: lab.provider.clone(),
        audit: lab.audit.clone(),
    };
    let mallory = round_trip(
        &restarted,
        6,
        as_subject("subject-of-mallory", "alex".into()),
    )
    .await
    .unwrap();
    assert_eq!(mallory.principal.name, fallback_name("subject-of-mallory"));
}

#[tokio::test]
async fn beyond_the_most_sign_ins_in_progress_the_oldest_is_dropped() {
    let key = Signer::ed("k1", 1);
    let lab = lab(&[&key]);
    let first = secrets(0);
    lab.sso
        .begin(&first, "/".into(), false, PLACE, NOW)
        .await
        .unwrap();
    for n in 1..=MAX_PENDING as u8 {
        lab.sso
            .begin(
                &secrets(n),
                "/".into(),
                false,
                &format!("192.0.2.{n}"),
                NOW + 1,
            )
            .await
            .unwrap();
    }
    assert_eq!(lab.sso.pending.lock().unwrap().len(), MAX_PENDING);
    let callback = Callback {
        state: Some(first.state.clone()),
        code: Some("c".into()),
        ..Callback::default()
    };
    let result = lab
        .sso
        .finish(&callback, Some(&first.state), PLACE, NOW + 2)
        .await;
    assert!(matches!(result, Err(SsoError::State(_))), "{result:?}");
}

#[tokio::test]
async fn one_place_cannot_push_out_the_sign_ins_of_the_others() {
    let key = Signer::ed("k1", 1);
    let lab = lab(&[&key]);
    let someone = secrets(0);
    lab.sso
        .begin(&someone, "/".into(), false, "198.51.100.7", NOW)
        .await
        .unwrap();
    for n in 1..=200u8 {
        lab.sso
            .begin(&secrets(n), "/".into(), false, PLACE, NOW + 1)
            .await
            .unwrap();
    }
    let pending = lab.sso.pending.lock().unwrap().len();
    assert_eq!(pending, MAX_PENDING_PER_PLACE + 1);
    let answer = round_trip_with(&lab, &someone, |nonce| key.sign(&good_claims(nonce))).await;
    assert!(answer.is_ok(), "{answer:?}");
}

#[tokio::test]
async fn refusals_anyone_can_cause_are_recorded_within_a_limit() {
    let key = Signer::ed("k1", 1);
    let lab = lab(&[&key]);
    // Garbage logout tokens from one place, one with an algorithm name of
    // twelve kilobytes.
    let long = format!(
        "{}.e30.c2ln",
        URL_SAFE_NO_PAD.encode(json!({"alg": "A".repeat(12_000)}).to_string())
    );
    for n in 0..50 {
        let token = if n == 0 {
            long.clone()
        } else {
            format!("x{n}")
        };
        assert!(lab.sso.logout_target(&token, PLACE, NOW).await.is_err());
    }
    let recorded = refused_with(&lab).await;
    assert_eq!(
        recorded.len(),
        REFUSALS_PER_PLACE as usize + 1,
        "{recorded:?}"
    );
    assert!(recorded
        .iter()
        .all(|why| why.chars().count() <= REASON_LIMIT));
    assert!(
        recorded[0].contains("without being recorded"),
        "{recorded:?}"
    );
    // Unknown states at the callback count against the same limit.
    let unknown = Callback {
        state: Some("ff".repeat(32)),
        code: Some("c".into()),
        ..Callback::default()
    };
    let result = lab.sso.finish(&unknown, None, PLACE, NOW + 1).await;
    assert!(matches!(result, Err(SsoError::State(_))), "{result:?}");
    assert_eq!(
        refused_with(&lab).await.len(),
        REFUSALS_PER_PLACE as usize + 1
    );
    // Another place is recorded, and its address with it.
    let result = lab
        .sso
        .finish(&unknown, None, "198.51.100.7", NOW + 1)
        .await;
    assert!(result.is_err());
    let events = lab.audit.recent(1).await.unwrap();
    assert_eq!(events[0].action, SIGN_IN_ACTION);
    assert!(
        events[0].target.ends_with("from 198.51.100.7"),
        "{events:?}"
    );
    // A new window records again.
    let later = NOW + REFUSALS_WINDOW;
    assert!(lab.sso.logout_target("x", PLACE, later).await.is_err());
    assert_eq!(
        refused_with(&lab).await.len(),
        REFUSALS_PER_PLACE as usize + 3
    );

    // Many places together: at most REFUSALS_IN_ALL, and one more that
    // says so.
    let lab = self::lab(&[&key]);
    for n in 0..200u32 {
        let place = format!("2001:db8::{n:x}");
        for _ in 0..3 {
            assert!(lab.sso.logout_target("x", &place, NOW).await.is_err());
        }
    }
    let recorded = refused_with(&lab).await;
    assert_eq!(recorded.len(), REFUSALS_IN_ALL as usize + 1);
}

/// A back-channel logout token for `claims`.
fn logout_claims() -> Value {
    json!({
        "iss": ISSUER,
        "aud": CLIENT,
        "iat": NOW,
        "jti": "logout-1",
        "sub": "f3a1c0de-0000-4000-8000-000000000001",
        "sid": "provider-session-1",
        "events": { BACKCHANNEL_EVENT: {} },
    })
}

#[tokio::test]
async fn a_back_channel_logout_names_the_sessions_it_ends_once() {
    let key = Signer::ed("k1", 1);
    let lab = lab(&[&key]);
    let signed_in = round_trip(&lab, 1, |nonce| key.sign(&good_claims(nonce)))
        .await
        .unwrap();
    let header = json!({"alg": "EdDSA", "kid": "k1", "typ": "logout+jwt"});
    let token = key.sign_with_header(&header, &logout_claims());
    let target = lab
        .sso
        .logout_target(&token, PLACE, NOW + 10)
        .await
        .unwrap();
    assert!(target.matches(&signed_in.origin));
    let other = signed_in.origin.replace(
        &signed_in.origin[signed_in.origin.len() - 16..],
        "0000000000000000",
    );
    assert!(
        !target.matches(&other),
        "another provider session of the same person"
    );
    assert!(!target.matches("token:0123456789abcdef"));
    let replay = lab.sso.logout_target(&token, PLACE, NOW + 11).await;
    assert!(
        matches!(replay, Err(SsoError::Token(ref why)) if why.contains("already used")),
        "{replay:?}"
    );

    // By subject alone: every session of that person.
    let mut claims = logout_claims();
    claims["jti"] = json!("logout-2");
    claims.as_object_mut().unwrap().remove("sid");
    let target = lab
        .sso
        .logout_target(&key.sign_with_header(&header, &claims), PLACE, NOW + 10)
        .await
        .unwrap();
    assert!(target.matches(&signed_in.origin) && target.matches(&other));
}

#[tokio::test]
async fn a_forged_or_wrong_logout_token_is_refused_and_audited() {
    let key = Signer::ed("k1", 1);
    let lab = lab(&[&key]);
    let header = json!({"alg": "EdDSA", "kid": "k1"});
    let cases: Vec<Case> = vec![
        (
            "not a logout token",
            Box::new(|c| {
                c.as_object_mut().unwrap().remove("events");
            }),
        ),
        ("no nonce", Box::new(|c| c["nonce"] = json!("x"))),
        (
            "neither",
            Box::new(|c| {
                let o = c.as_object_mut().unwrap();
                o.remove("sub");
                o.remove("sid");
            }),
        ),
        (
            "no jti",
            Box::new(|c| {
                c.as_object_mut().unwrap().remove("jti");
            }),
        ),
        ("too old", Box::new(|c| c["iat"] = json!(NOW - 3600))),
        (
            "issued by",
            Box::new(|c| c["iss"] = json!("https://evil.example.com")),
        ),
        ("another client", Box::new(|c| c["aud"] = json!("x"))),
        ("not valid yet", Box::new(|c| c["nbf"] = json!(NOW + 3600))),
    ];
    for (n, (part, change)) in cases.into_iter().enumerate() {
        let mut claims = logout_claims();
        claims["jti"] = json!(format!("case-{n}"));
        change(&mut claims);
        let result = lab
            .sso
            .logout_target(&key.sign_with_header(&header, &claims), PLACE, NOW)
            .await;
        assert!(
            matches!(result, Err(SsoError::Token(ref why)) if why.contains(part)),
            "{part}: {result:?}"
        );
    }
    let id_token_typed = key.sign_with_header(
        &json!({"alg": "EdDSA", "kid": "k1", "typ": "at+jwt"}),
        &logout_claims(),
    );
    assert!(lab
        .sso
        .logout_target(&id_token_typed, PLACE, NOW)
        .await
        .is_err());
    let forged = Signer::ed("k1", 66).sign_with_header(&header, &logout_claims());
    assert!(lab.sso.logout_target(&forged, PLACE, NOW).await.is_err());
    assert_eq!(refused_with(&lab).await.len(), 10);
}

#[tokio::test]
async fn signing_out_at_the_provider_too_is_offered_when_both_want_it() {
    let key = Signer::ed("k1", 1);
    let lab = lab(&[&key]);
    let url = lab.sso.end_session_url(NOW).await.unwrap();
    assert_eq!(
        url,
        format!("{ISSUER}/protocol/logout?client_id=paapeos&post_logout_redirect_uri=https%3A%2F%2Fpaapeos.example.com%2Flogin")
    );
    let mut config = config();
    config.logout = false;
    assert!(lab_with(config, &[&key])
        .sso
        .end_session_url(NOW)
        .await
        .is_none());
    lab.provider.metadata.lock().unwrap().end_session_endpoint = None;
    let lab = self::lab(&[&key]);
    lab.provider.metadata.lock().unwrap().end_session_endpoint = None;
    assert!(lab.sso.end_session_url(NOW).await.is_none());
}

#[test]
fn the_configuration_never_shows_its_secret() {
    assert!(!format!("{:?}", config()).contains("client-secret"));
    let tokens = TokenResponse {
        id_token: Some("eyJ.secret.token".into()),
        access_token: Some("access-secret".into()),
        token_type: None,
    };
    assert!(!format!("{tokens:?}").contains("secret"));
}

#[test]
fn member_groups_make_members_and_leave_older_sessions_alone() {
    let mut mapping = RoleMapping {
        claim: "groups".into(),
        operator: vec!["lab-admins".into()],
        viewer: vec!["family".into()],
        member: vec!["kids".into()],
    };
    let kid: Claims = serde_json::from_value(json!({"groups": ["kids"]})).unwrap();
    assert_eq!(mapping.role(&kid), Some(Role::Member));
    let both: Claims = serde_json::from_value(json!({"groups": ["kids", "family"]})).unwrap();
    assert_eq!(
        mapping.role(&both),
        Some(Role::Viewer),
        "the highest role wins"
    );
    mapping.member.clear();
    assert_eq!(mapping.role(&kid), None);

    // A server from before members signs nobody out by upgrading: without
    // member_groups the fingerprint is what it was.
    let before = config();
    let old = fingerprint(&format!(
        "{}\n{}\n{}\n{}",
        before.roles.claim, "lab-admins", "family", before.name_claim
    ));
    assert_eq!(before.policy_fingerprint(), old);
    let mut with_members = config();
    with_members.roles.member = vec!["kids".into()];
    assert_ne!(with_members.policy_fingerprint(), old);
}

#[tokio::test]
async fn a_person_never_signs_in_as_a_programs_credential() {
    let key = Signer::ed("k1", 1);
    let lab = lab(&[&key]);
    // A program holds a credential named "hermes" (ADR 22).
    paapeos_core::ports::StateStore::put(
        lab.audit.as_ref(),
        "credential-names/hermes",
        b"0123".to_vec(),
    )
    .await
    .unwrap();
    let signed = round_trip(&lab, 1, |nonce: &str| {
        let mut claims = good_claims(nonce);
        claims["sub"] = json!("subject-of-hermes");
        claims["preferred_username"] = json!("hermes");
        key.sign(&claims)
    })
    .await
    .unwrap();
    assert_eq!(signed.principal.name, fallback_name("subject-of-hermes"));
}
