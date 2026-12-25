//! Single sign-on with an OpenID Connect provider: what paapeOS reads from
//! one, and the port that reaches it.
//!
//! paapeOS is a *relying party*: people sign in at a provider the owner
//! runs or chose, and paapeOS checks what comes back (ADR 10). Any provider
//! that follows [OpenID Connect Core 1.0] and [Discovery 1.0] works; none
//! is named or assumed here.
//!
//! The types below are the parts of the provider's documents paapeOS uses.
//! Fields a provider may leave out are `Option`s, and fields paapeOS does
//! not use are ignored, so a provider that sends more still parses.
//!
//! [OpenID Connect Core 1.0]: https://openid.net/specs/openid-connect-core-1_0.html
//! [Discovery 1.0]: https://openid.net/specs/openid-connect-discovery-1_0.html

use crate::ports::ProviderResult;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// What a provider says about itself at
/// `<issuer>/.well-known/openid-configuration`.
///
/// # Examples
///
/// ```
/// use paapeos_core::identity::ProviderMetadata;
///
/// let metadata: ProviderMetadata = serde_json::from_str(r#"{
///     "issuer": "https://id.example.com",
///     "authorization_endpoint": "https://id.example.com/authorize",
///     "token_endpoint": "https://id.example.com/token",
///     "jwks_uri": "https://id.example.com/keys",
///     "response_types_supported": ["code"]
/// }"#)?;
/// assert_eq!(metadata.issuer, "https://id.example.com");
/// assert!(metadata.end_session_endpoint.is_none());
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderMetadata {
    /// The issuer identifier. It must be exactly the configured issuer.
    pub issuer: String,
    /// Where a browser is sent to sign in.
    pub authorization_endpoint: String,
    /// Where paapeOS exchanges a code for tokens.
    pub token_endpoint: String,
    /// The provider's public signing keys, as a JSON Web Key Set.
    pub jwks_uri: String,
    /// Where paapeOS may read more claims about the person, when asked to.
    #[serde(default)]
    pub userinfo_endpoint: Option<String>,
    /// Where a browser is sent to sign out at the provider too
    /// (RP-initiated logout), when the provider offers it.
    #[serde(default)]
    pub end_session_endpoint: Option<String>,
    /// The PKCE methods the provider accepts, when it says.
    #[serde(default)]
    pub code_challenge_methods_supported: Option<Vec<String>>,
    /// The algorithms the provider signs ID tokens with, when it says.
    #[serde(default)]
    pub id_token_signing_alg_values_supported: Option<Vec<String>>,
    /// Whether the provider names itself (`iss`) in every authorization
    /// response ([RFC 9207]).
    ///
    /// [RFC 9207]: https://www.rfc-editor.org/rfc/rfc9207
    #[serde(default)]
    pub authorization_response_iss_parameter_supported: Option<bool>,
    /// Whether the provider tells relying parties when someone signs out
    /// there (back-channel logout).
    #[serde(default)]
    pub backchannel_logout_supported: Option<bool>,
    /// The claims the provider may put in its tokens, when it says. One
    /// that lists them without `auth_time` never says when somebody
    /// authenticated there.
    #[serde(default)]
    pub claims_supported: Option<Vec<String>>,
}

/// One public key of a provider, as a JSON Web Key ([RFC 7517]). Only the
/// members of the key types paapeOS verifies with are read.
///
/// [RFC 7517]: https://www.rfc-editor.org/rfc/rfc7517
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Jwk {
    /// The key type: `RSA`, `EC` or `OKP`.
    pub kty: String,
    /// The key's id, which a token names in its header.
    #[serde(default)]
    pub kid: Option<String>,
    /// The one algorithm this key is for, when the provider says.
    #[serde(default)]
    pub alg: Option<String>,
    /// What the key is for: `sig` or `enc`.
    #[serde(default, rename = "use")]
    pub usage: Option<String>,
    /// RSA modulus, base64url.
    #[serde(default)]
    pub n: Option<String>,
    /// RSA public exponent, base64url.
    #[serde(default)]
    pub e: Option<String>,
    /// The curve of an `EC` or `OKP` key: `P-256`, `P-384`, `Ed25519`.
    #[serde(default)]
    pub crv: Option<String>,
    /// The x coordinate (EC) or the public key (OKP), base64url.
    #[serde(default)]
    pub x: Option<String>,
    /// The y coordinate of an EC key, base64url.
    #[serde(default)]
    pub y: Option<String>,
}

/// A provider's public keys.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct JwkSet {
    /// The keys, in the provider's order.
    pub keys: Vec<Jwk>,
}

/// One value of a claim: what a JSON value can be.
///
/// # Examples
///
/// ```
/// use paapeos_core::identity::{ClaimValue, Claims};
///
/// let claims: Claims = serde_json::from_str(r#"{"sub": "1", "groups": ["lab"], "n": 3}"#)?;
/// assert_eq!(claims["sub"].as_text(), Some("1"));
/// assert_eq!(claims["groups"], ClaimValue::List(vec![ClaimValue::Text("lab".into())]));
/// assert_eq!(claims["n"].as_number(), Some(3.0));
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ClaimValue {
    /// `null`.
    Null,
    /// `true` or `false`.
    Bool(bool),
    /// A number.
    Number(f64),
    /// A string.
    Text(String),
    /// An array.
    List(Vec<ClaimValue>),
    /// An object.
    Map(BTreeMap<String, ClaimValue>),
}

impl ClaimValue {
    /// The string, when the value is one.
    #[must_use]
    pub fn as_text(&self) -> Option<&str> {
        match self {
            ClaimValue::Text(text) => Some(text),
            _ => None,
        }
    }

    /// The number, when the value is one.
    #[must_use]
    pub fn as_number(&self) -> Option<f64> {
        match self {
            ClaimValue::Number(number) => Some(*number),
            _ => None,
        }
    }
}

/// The claims of a token or of the userinfo answer, by name.
pub type Claims = BTreeMap<String, ClaimValue>;

/// Exchanging an authorization code for tokens at the token endpoint
/// (authorization code flow with PKCE).
#[derive(Clone)]
pub struct CodeExchange {
    /// The provider's token endpoint.
    pub token_endpoint: String,
    /// The code the provider handed the browser.
    pub code: String,
    /// The redirect URI the code was asked for with.
    pub redirect_uri: String,
    /// paapeOS's client id at the provider.
    pub client_id: String,
    /// paapeOS's client secret, for a confidential client; sent with HTTP
    /// Basic authentication. `None` for a public client.
    pub client_secret: Option<String>,
    /// The PKCE code verifier.
    pub code_verifier: String,
}

impl std::fmt::Debug for CodeExchange {
    /// Never shows the code, the secret or the verifier.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CodeExchange")
            .field("token_endpoint", &self.token_endpoint)
            .field("redirect_uri", &self.redirect_uri)
            .field("client_id", &self.client_id)
            .finish_non_exhaustive()
    }
}

/// What the token endpoint answers.
#[derive(Clone, Default, Deserialize)]
pub struct TokenResponse {
    /// The ID token: who signed in, signed by the provider.
    #[serde(default)]
    pub id_token: Option<String>,
    /// An access token, used only to read the userinfo endpoint.
    #[serde(default)]
    pub access_token: Option<String>,
    /// The access token's type, normally `Bearer`.
    #[serde(default)]
    pub token_type: Option<String>,
}

impl std::fmt::Debug for TokenResponse {
    /// Never shows the tokens.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TokenResponse")
            .field("id_token", &self.id_token.as_ref().map(|_| "…"))
            .field("access_token", &self.access_token.as_ref().map(|_| "…"))
            .field("token_type", &self.token_type)
            .finish()
    }
}

/// The button a provider prescribes for signing in with it, in place of this
/// server's own: a white one with its mark and its letter (ADR 84).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProviderButton {
    /// The name the sentence on the button says.
    pub name: &'static str,
    /// Its mark, a PNG image.
    pub mark: &'static [u8],
    /// The letters of that sentence, in WOFF2.
    pub font: &'static [u8],
    /// Under what licence the font is handed on.
    pub font_licence: &'static str,
}

/// An OpenID Connect provider, reached over the network. A **read** port:
/// paapeOS changes nothing at the provider.
///
/// The adapter only moves documents; every check (issuer, signature,
/// audience, nonce, expiry) is the use case's.
#[async_trait]
pub trait IdentityProvider: Send + Sync {
    /// The provider's metadata, from `<issuer>/.well-known/openid-configuration`.
    ///
    /// # Errors
    ///
    /// When the provider cannot be reached or answers something that is not
    /// a metadata document.
    async fn metadata(&self, issuer: &str) -> ProviderResult<ProviderMetadata>;

    /// The provider's public keys, from `jwks_uri`.
    ///
    /// # Errors
    ///
    /// When the provider cannot be reached or answers something that is not
    /// a key set.
    async fn keys(&self, jwks_uri: &str) -> ProviderResult<JwkSet>;

    /// Exchanges a code for tokens.
    ///
    /// # Errors
    ///
    /// When the provider cannot be reached, refuses the code (an OAuth error
    /// answer), or answers something unreadable.
    async fn exchange(&self, request: &CodeExchange) -> ProviderResult<TokenResponse>;

    /// The claims the userinfo endpoint gives for `access_token`.
    ///
    /// # Errors
    ///
    /// When the provider cannot be reached, refuses the token, or answers
    /// something that is not a JSON object (a signed userinfo answer is not
    /// read).
    async fn userinfo(&self, endpoint: &str, access_token: &str) -> ProviderResult<Claims>;

    /// The button `issuer` prescribes; `None` for one that leaves it to who
    /// draws the page.
    fn button(&self, issuer: &str) -> Option<ProviderButton> {
        let _ = issuer;
        None
    }
}
