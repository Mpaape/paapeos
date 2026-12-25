//! An OpenID Connect provider over HTTPS: the adapter of the
//! [`IdentityProvider`] port.
//!
//! It only moves documents: the metadata, the key set, the token answer and
//! the userinfo answer. Every check is the single sign-on use case's
//! (`paapeos_app::sso`). It follows the shared client's redirect rules (same
//! host, never down to `http`), and never puts the client secret, a code or
//! a token in an error message.

use crate::http::{self, HttpSettings};
use paapeos_core::async_trait;
use paapeos_core::identity::{
    Claims, CodeExchange, IdentityProvider, JwkSet, ProviderButton, ProviderMetadata, TokenResponse,
};
use paapeos_core::ports::{ProviderError, ProviderResult};
use reqwest::Client;
use serde::de::DeserializeOwned;
use serde_json::Value;

/// What errors name the provider as.
const NAME: &str = "identity provider";
/// The longest answer read from the provider, in bytes: far above any real
/// metadata, key set, token or userinfo answer, and small enough that a
/// misbehaving provider cannot make paapeOS hold much memory.
pub const MAX_ANSWER: usize = 256 * 1024;
/// The most keys a key set may publish. Providers publish a handful (the
/// current key and the next, per algorithm).
pub const MAX_KEYS: usize = 64;

/// An identity provider reached with the shared HTTP client.
///
/// # Examples
///
/// ```
/// use paapeos_providers::http::HttpSettings;
/// use paapeos_providers::oidc::OidcHttp;
///
/// let provider = OidcHttp::new(&HttpSettings::default())?;
/// # let _ = provider;
/// # Ok::<(), paapeos_core::ports::ProviderError>(())
/// ```
#[derive(Debug, Clone)]
pub struct OidcHttp {
    client: Client,
}

impl OidcHttp {
    /// An adapter with the time limit and the extra certificate authorities
    /// of `[http]`.
    ///
    /// # Errors
    ///
    /// When the HTTP client cannot be built (an unreadable certificate
    /// authority file).
    pub fn new(settings: &HttpSettings) -> ProviderResult<OidcHttp> {
        Ok(OidcHttp {
            client: http::client(settings, None)?,
        })
    }
}

/// The address of the metadata document of `issuer` (Discovery 1.0, 4).
#[must_use]
pub fn discovery_url(issuer: &str) -> String {
    format!(
        "{}/.well-known/openid-configuration",
        issuer.trim_end_matches('/')
    )
}

fn read<T: DeserializeOwned>(body: Value, what: &str) -> ProviderResult<T> {
    serde_json::from_value(body)
        .map_err(|_| ProviderError::Invalid(format!("{NAME}: the {what} cannot be read")))
}

/// The OAuth error code of a token endpoint's refusal, kept to plain
/// characters.
fn oauth_error(body: &str) -> Option<String> {
    let value: Value = serde_json::from_str(body).ok()?;
    let code: String = value
        .get("error")?
        .as_str()?
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .take(60)
        .collect();
    (!code.is_empty()).then_some(code)
}

#[async_trait]
impl IdentityProvider for OidcHttp {
    fn button(&self, issuer: &str) -> Option<ProviderButton> {
        crate::google::button(issuer)
    }

    async fn metadata(&self, issuer: &str) -> ProviderResult<ProviderMetadata> {
        let body =
            http::json_capped(self.client.get(discovery_url(issuer)), NAME, MAX_ANSWER).await?;
        read(body, "metadata")
    }

    async fn keys(&self, jwks_uri: &str) -> ProviderResult<JwkSet> {
        let body = http::json_capped(self.client.get(jwks_uri), NAME, MAX_ANSWER).await?;
        let set: JwkSet = read(body, "key set")?;
        if set.keys.len() > MAX_KEYS {
            return Err(ProviderError::Invalid(format!(
                "{NAME}: the key set has {} keys, more than {MAX_KEYS}",
                set.keys.len()
            )));
        }
        Ok(set)
    }

    async fn exchange(&self, request: &CodeExchange) -> ProviderResult<TokenResponse> {
        let mut form = vec![
            ("grant_type", "authorization_code"),
            ("code", request.code.as_str()),
            ("redirect_uri", request.redirect_uri.as_str()),
            ("code_verifier", request.code_verifier.as_str()),
        ];
        let mut builder = self
            .client
            .post(&request.token_endpoint)
            .header(reqwest::header::ACCEPT, "application/json");
        match &request.client_secret {
            // client_secret_basic, which every provider must support.
            Some(secret) => {
                builder =
                    builder.basic_auth(form_encode(&request.client_id), Some(form_encode(secret)));
            }
            None => form.push(("client_id", request.client_id.as_str())),
        }
        let response = builder.form(&form).send().await.map_err(|error| {
            let message = format!("{NAME}: the token request failed");
            if error.is_timeout() {
                ProviderError::Timeout(message)
            } else {
                ProviderError::Unreachable(message)
            }
        })?;
        let status = response.status();
        let body = http::capped_body(response, NAME, MAX_ANSWER).await?;
        let body = String::from_utf8_lossy(&body);
        if !status.is_success() {
            return Err(match oauth_error(&body) {
                Some(code) => ProviderError::Unauthorized(format!(
                    "{NAME}: the token endpoint refused the code ({code})"
                )),
                None => http::status_error(NAME, status.as_u16()),
            });
        }
        serde_json::from_str(&body)
            .map_err(|_| ProviderError::Invalid(format!("{NAME}: the token answer cannot be read")))
    }

    async fn userinfo(&self, endpoint: &str, access_token: &str) -> ProviderResult<Claims> {
        let body = http::json_capped(
            self.client
                .get(endpoint)
                .bearer_auth(access_token)
                .header(reqwest::header::ACCEPT, "application/json"),
            NAME,
            MAX_ANSWER,
        )
        .await?;
        read(body, "userinfo answer")
    }
}

/// `application/x-www-form-urlencoded` encoding, which HTTP Basic credentials
/// of an OAuth client use (RFC 6749, 2.3.1).
fn form_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'*' => {
                out.push(byte as char);
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_metadata_address_follows_the_issuer() {
        assert_eq!(
            discovery_url("https://id.example.com/realms/lab/"),
            "https://id.example.com/realms/lab/.well-known/openid-configuration"
        );
    }

    #[test]
    fn client_credentials_are_form_encoded_for_basic_authentication() {
        assert_eq!(form_encode("pa ss:wörd/+"), "pa+ss%3Aw%C3%B6rd%2F%2B");
    }

    #[test]
    fn only_the_oauth_error_code_of_a_refusal_is_kept() {
        assert_eq!(
            oauth_error(r#"{"error":"invalid_grant","error_description":"code abc123 used"}"#),
            Some("invalid_grant".into())
        );
        assert_eq!(oauth_error(r#"{"error":"<b>x</b>"}"#), Some("bxb".into()));
        assert_eq!(oauth_error("not json"), None);
    }
}

/// The adapter against a provider served on this machine.
#[cfg(test)]
mod over_http {
    use super::*;
    use axum::extract::Form;
    use axum::http::{HeaderMap, StatusCode};
    use axum::response::IntoResponse;
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use serde_json::json;
    use std::collections::HashMap;

    async fn serve() -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let issuer = base.clone();
        let app = Router::new()
            .route(
                "/.well-known/openid-configuration",
                get(move || {
                    let issuer = issuer.clone();
                    async move {
                        Json(json!({
                            "issuer": issuer,
                            "authorization_endpoint": format!("{issuer}/auth"),
                            "token_endpoint": format!("{issuer}/token"),
                            "jwks_uri": format!("{issuer}/keys"),
                            "userinfo_endpoint": format!("{issuer}/userinfo"),
                            "subject_types_supported": ["public"],
                        }))
                    }
                }),
            )
            .route(
                "/keys",
                get(|| async {
                    Json(json!({"keys": [
                        {"kty": "OKP", "crv": "Ed25519", "kid": "a", "x": "AAAA"},
                        {"kty": "oct", "kid": "ignored-member", "k": "c2VjcmV0"}
                    ]}))
                }),
            )
            .route(
                "/token",
                post(|headers: HeaderMap, Form(form): Form<HashMap<String, String>>| async move {
                    // "paapeos:s3cr t" in HTTP Basic, form-encoded first.
                    let basic = headers
                        .get("authorization")
                        .and_then(|value| value.to_str().ok())
                        .unwrap_or_default()
                        .to_string();
                    let good = basic == "Basic cGFhcGVvczpzM2NyK3Q="
                        && form.get("grant_type").map(String::as_str) == Some("authorization_code")
                        && form.get("code_verifier").map(String::as_str) == Some("v".repeat(43).as_str())
                        && form.get("code").map(String::as_str) == Some("good-code");
                    if good {
                        Json(json!({"id_token": "h.p.s", "access_token": "at", "token_type": "Bearer"}))
                            .into_response()
                    } else {
                        (
                            StatusCode::BAD_REQUEST,
                            Json(json!({"error": "invalid_grant", "error_description": "secret detail"})),
                        )
                            .into_response()
                    }
                }),
            )
            .route(
                "/huge",
                get(|| async { huge() }).post(|| async { huge() }),
            )
            .route(
                "/many-keys",
                get(|| async {
                    let keys: Vec<Value> = (0..=MAX_KEYS)
                        .map(|n| json!({"kty": "OKP", "crv": "Ed25519", "kid": n.to_string(), "x": "AAAA"}))
                        .collect();
                    Json(json!({ "keys": keys }))
                }),
            )
            .route(
                "/userinfo",
                get(|headers: HeaderMap| async move {
                    if headers.get("authorization").and_then(|v| v.to_str().ok()) == Some("Bearer at") {
                        Json(json!({"sub": "1", "groups": ["family"]})).into_response()
                    } else {
                        StatusCode::UNAUTHORIZED.into_response()
                    }
                }),
            );
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        base
    }

    /// A JSON answer of a few megabytes, sent in pieces without a length.
    fn huge() -> axum::response::Response {
        let pieces = std::iter::once(Ok::<_, std::io::Error>(b"{\"keys\": [\"".to_vec()))
            .chain((0..64).map(|_| Ok(vec![b'a'; 64 * 1024])))
            .chain(std::iter::once(Ok(b"\"]}".to_vec())));
        axum::body::Body::from_stream(futures::stream::iter(pieces)).into_response()
    }

    fn exchange(base: &str, code: &str) -> CodeExchange {
        CodeExchange {
            token_endpoint: format!("{base}/token"),
            code: code.to_string(),
            redirect_uri: "https://paapeos.example.com/login/sso/callback".into(),
            client_id: "paapeos".into(),
            client_secret: Some("s3cr t".into()),
            code_verifier: "v".repeat(43),
        }
    }

    #[tokio::test]
    async fn documents_move_and_refusals_keep_only_the_error_code() {
        let base = serve().await;
        let provider = OidcHttp::new(&HttpSettings::default()).unwrap();
        let metadata = provider.metadata(&base).await.unwrap();
        assert_eq!(metadata.issuer, base);
        let keys = provider.keys(&metadata.jwks_uri).await.unwrap();
        assert_eq!(
            keys.keys.len(),
            2,
            "unknown key types parse and are skipped later"
        );
        let tokens = provider
            .exchange(&exchange(&base, "good-code"))
            .await
            .unwrap();
        assert_eq!(tokens.id_token.as_deref(), Some("h.p.s"));
        let refused = provider
            .exchange(&exchange(&base, "bad-code"))
            .await
            .unwrap_err();
        assert_eq!(refused.kind(), "unauthorized");
        assert!(refused.to_string().contains("invalid_grant"));
        assert!(!refused.to_string().contains("secret detail"));
        assert!(!refused.to_string().contains("bad-code"));
        let claims = provider
            .userinfo(&format!("{base}/userinfo"), "at")
            .await
            .unwrap();
        assert_eq!(claims["sub"].as_text(), Some("1"));
        let denied = provider
            .userinfo(&format!("{base}/userinfo"), "other")
            .await;
        assert_eq!(denied.unwrap_err().kind(), "unauthorized");
    }

    #[tokio::test]
    async fn a_provider_cannot_make_paapeos_read_a_huge_answer() {
        let base = serve().await;
        let provider = OidcHttp::new(&HttpSettings::default()).unwrap();
        let huge = format!("{base}/huge");
        let too_long = |error: ProviderError| {
            assert!(error.to_string().contains("longer than"), "{error}");
        };
        too_long(provider.keys(&huge).await.unwrap_err());
        too_long(provider.userinfo(&huge, "at").await.unwrap_err());
        let mut request = exchange(&base, "good-code");
        request.token_endpoint = huge;
        too_long(provider.exchange(&request).await.unwrap_err());
        let many = provider
            .keys(&format!("{base}/many-keys"))
            .await
            .unwrap_err();
        assert!(many.to_string().contains("more than"), "{many}");
    }
}
