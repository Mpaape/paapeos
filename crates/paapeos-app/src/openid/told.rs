//! What an application is told, in the messages of the crate `openidconnect`:
//! where everything is, the public keys, and who somebody is.

use super::keys::Key;
use super::{paths, Grant, TOKEN_FOR};
use chrono::{DateTime, Utc};
use openidconnect::core::{
    CoreAuthDisplay, CoreClaimName, CoreClaimType, CoreClientAuthMethod, CoreGenderClaim,
    CoreGrantType, CoreJsonWebKey, CoreJsonWebKeySet, CoreJweContentEncryptionAlgorithm,
    CoreJweKeyManagementAlgorithm, CoreJwsSigningAlgorithm, CoreResponseMode, CoreResponseType,
    CoreRsaPrivateSigningKey, CoreSubjectIdentifierType, CoreTokenType,
};
use openidconnect::{
    AccessToken, AdditionalClaims, AdditionalProviderMetadata, Audience, AuthUrl,
    AuthenticationMethodReference, EmptyExtraTokenFields, EndSessionUrl, EndUserEmail, EndUserName,
    EndUserUsername, IdToken, IdTokenClaims, IdTokenFields, IssuerUrl, JsonWebKeyId,
    JsonWebKeySetUrl, LocalizedClaim, Nonce, OAuth2TokenResponse, PrivateSigningKey,
    ProviderMetadata, ResponseTypes, Scope, StandardClaims, StandardTokenResponse,
    SubjectIdentifier, TokenUrl, UserInfoClaims, UserInfoUrl,
};
use paapeos_core::model::Role;
use paapeos_core::openid::Scopes;
use paapeos_core::ports::{ProviderError, ProviderResult};
use paapeos_core::roster::state_key;
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// Seconds an ID token is good for: it is read once, when it comes.
const ID_FOR: u64 = 600;
/// How the ID token says that a code of an authenticator app was typed
/// (RFC 8176).
pub const METHOD_CODE: &str = "otp";

/// Who an application is told of: a user of this server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Person<'a> {
    /// The name everything records.
    pub name: &'a str,
    /// Which user of that name they are.
    pub generation: u64,
    /// The name people read.
    pub shown: &'a str,
    /// What their session may do.
    pub role: Role,
    /// The first address of an account of theirs.
    pub email: Option<&'a str>,
}

/// What the protocol has no name for, and every application calls so.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Groups {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    groups: Option<Vec<String>>,
}

impl AdditionalClaims for Groups {}

/// What the crate leaves out of the document of discovery.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct More {
    end_session_endpoint: EndSessionUrl,
    /// RFC 7636.
    code_challenge_methods_supported: Vec<String>,
    /// RFC 9207.
    authorization_response_iss_parameter_supported: bool,
}

impl AdditionalProviderMetadata for More {}

type Metadata = ProviderMetadata<
    More,
    CoreAuthDisplay,
    CoreClientAuthMethod,
    CoreClaimName,
    CoreClaimType,
    CoreGrantType,
    CoreJweContentEncryptionAlgorithm,
    CoreJweKeyManagementAlgorithm,
    CoreJsonWebKey,
    CoreResponseMode,
    CoreResponseType,
    CoreSubjectIdentifierType,
>;

fn bad(what: &str, error: impl std::fmt::Display) -> ProviderError {
    ProviderError::Invalid(format!("OpenID Connect: {what}: {error}"))
}

fn json(what: &str, message: &impl Serialize) -> ProviderResult<serde_json::Value> {
    serde_json::to_value(message).map_err(|error| bad(what, error))
}

/// The document of discovery of the server at `issuer`.
pub(super) fn discovery(issuer: &str) -> ProviderResult<serde_json::Value> {
    let at = |path: &str| format!("{issuer}{path}");
    let wrong = |error| bad("the server's own address", error);
    let words = |words: &[&str]| words.iter().map(|word| (*word).to_string()).collect();
    let claims = [
        "iss",
        "sub",
        "aud",
        "exp",
        "iat",
        "auth_time",
        "nonce",
        "amr",
        "at_hash",
        "name",
        "preferred_username",
        "email",
        "email_verified",
        "groups",
    ];
    let more = More {
        end_session_endpoint: EndSessionUrl::new(at(paths::SIGN_OUT)).map_err(wrong)?,
        code_challenge_methods_supported: words(&["S256"]),
        authorization_response_iss_parameter_supported: true,
    };
    let metadata = Metadata::new(
        IssuerUrl::new(issuer.to_string()).map_err(wrong)?,
        AuthUrl::new(at(paths::AUTHORIZE)).map_err(wrong)?,
        JsonWebKeySetUrl::new(at(paths::KEYS)).map_err(wrong)?,
        vec![ResponseTypes::new(vec![CoreResponseType::Code])],
        vec![CoreSubjectIdentifierType::Public],
        vec![CoreJwsSigningAlgorithm::RsaSsaPkcs1V15Sha256],
        more,
    )
    .set_token_endpoint(Some(TokenUrl::new(at(paths::TOKEN)).map_err(wrong)?))
    .set_userinfo_endpoint(Some(UserInfoUrl::new(at(paths::USERINFO)).map_err(wrong)?))
    .set_scopes_supported(Some(
        Scopes::ALL
            .iter()
            .map(|scope| Scope::new((*scope).to_string()))
            .collect(),
    ))
    .set_response_modes_supported(Some(vec![CoreResponseMode::Query]))
    .set_grant_types_supported(Some(vec![CoreGrantType::AuthorizationCode]))
    .set_token_endpoint_auth_methods_supported(Some(vec![
        CoreClientAuthMethod::ClientSecretBasic,
        CoreClientAuthMethod::ClientSecretPost,
    ]))
    .set_claims_supported(Some(
        claims
            .iter()
            .map(|claim| CoreClaimName::new((*claim).to_string()))
            .collect(),
    ))
    .set_claims_parameter_supported(Some(false))
    .set_request_parameter_supported(Some(false))
    // Without it a reader takes the default, which is that one is read.
    .set_request_uri_parameter_supported(Some(false));
    json("discovery", &metadata)
}

fn private(key: &Key) -> ProviderResult<CoreRsaPrivateSigningKey> {
    CoreRsaPrivateSigningKey::from_pem(&key.pem, Some(JsonWebKeyId::new(key.id.clone())))
        // The error names no value.
        .map_err(|_| bad("a key to sign with", "it cannot be read"))
}

/// The public halves of `keys`.
pub(super) fn public(keys: &[Key]) -> ProviderResult<serde_json::Value> {
    let keys: ProviderResult<Vec<CoreJsonWebKey>> = keys
        .iter()
        .map(|key| Ok(private(key)?.as_verification_key()))
        .collect();
    json("the public keys", &CoreJsonWebKeySet::new(keys?))
}

/// What `person` is called, as far as `scopes` go.
fn claims(scopes: Scopes, person: &Person<'_>) -> (StandardClaims<CoreGenderClaim>, Groups) {
    // Never the same for two: somebody added again under a freed name is
    // another one, and does not enter what was the other's.
    let subject = SubjectIdentifier::new(state_key(person.name, person.generation));
    let mut claims = StandardClaims::new(subject);
    if scopes.profile {
        let name = EndUserName::new(person.shown.to_string());
        claims = claims
            .set_name(Some(LocalizedClaim::from(name)))
            .set_preferred_username(Some(EndUserUsername::new(person.name.to_string())));
    }
    if let Some(email) = person.email.filter(|_| scopes.email) {
        // An administrator wrote it, with a proof of who they are (ADR 84).
        claims = claims
            .set_email(Some(EndUserEmail::new(email.to_string())))
            .set_email_verified(Some(true));
    }
    let groups = scopes.groups.then(|| vec![person.role.slug().to_string()]);
    (claims, Groups { groups })
}

/// Who `person` is, as the access token reads it.
pub(super) fn who(scopes: Scopes, person: &Person<'_>) -> ProviderResult<serde_json::Value> {
    let (claims, groups) = claims(scopes, person);
    json("who somebody is", &UserInfoClaims::new(claims, groups))
}

fn date(unix: u64) -> DateTime<Utc> {
    let seconds = i64::try_from(unix).unwrap_or(i64::MAX);
    DateTime::from_timestamp(seconds, 0).unwrap_or(DateTime::<Utc>::MAX_UTC)
}

/// The answer to a code: the ID token, signed with the first of `keys`, and
/// the token `access`.
pub(super) fn tokens(
    issuer: &str,
    grant: &Grant,
    person: &Person<'_>,
    keys: &[Key],
    access: String,
    now: u64,
) -> ProviderResult<serde_json::Value> {
    let key = keys
        .first()
        .ok_or_else(|| bad("a key to sign with", "there is none"))?;
    let access = AccessToken::new(access);
    let (standard, groups) = claims(grant.scopes, person);
    let issuer = IssuerUrl::new(issuer.to_string())
        .map_err(|error| bad("the server's own address", error))?;
    let methods = grant
        .with_code
        .then(|| vec![AuthenticationMethodReference::new(METHOD_CODE.to_string())]);
    let claims = IdTokenClaims::new(
        issuer,
        vec![Audience::new(grant.client.clone())],
        date(now.saturating_add(ID_FOR)),
        date(now),
        standard,
        groups,
    )
    .set_auth_time(Some(date(grant.proved_at)))
    .set_auth_method_refs(methods)
    .set_nonce(grant.nonce.clone().map(Nonce::new));
    let id: IdToken<
        Groups,
        CoreGenderClaim,
        CoreJweContentEncryptionAlgorithm,
        CoreJwsSigningAlgorithm,
    > = IdToken::new(
        claims,
        &private(key)?,
        CoreJwsSigningAlgorithm::RsaSsaPkcs1V15Sha256,
        Some(&access),
        None,
    )
    .map_err(|error| bad("an ID token", error))?;
    let mut answer = StandardTokenResponse::new(
        access,
        CoreTokenType::Bearer,
        IdTokenFields::new(Some(id), EmptyExtraTokenFields {}),
    );
    answer.set_expires_in(Some(&Duration::from_secs(TOKEN_FOR)));
    answer.set_scopes(Some(
        grant
            .scopes
            .names()
            .into_iter()
            .map(|scope| Scope::new(scope.to_string()))
            .collect(),
    ));
    debug_assert!(answer.expires_in().is_some());
    json("the tokens", &answer)
}
