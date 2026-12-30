//! An application that signs people in with paapeOS, end to end (ADR 85): the
//! real `paaped` binary, and an application that is a client of the crate
//! `openidconnect`, with a browser between the two. (What is refused, and the
//! code of an authenticator app, are in `paapeos-web`.)

mod support;

use openidconnect::core::{CoreAuthenticationFlow, CoreClient, CoreProviderMetadata};
use openidconnect::{
    http, AuthorizationCode, ClientId, ClientSecret, CsrfToken, HttpRequest, HttpResponse,
    IssuerUrl, Nonce, OAuth2TokenResponse, PkceCodeChallenge, RedirectUrl, Scope, TokenResponse,
};
use std::collections::BTreeMap;
use support::house::browser_of;
use support::{Lab, LabOptions, TempDir};

const BASE: &str = "https://paapeos.home.example.org";
const MODELS: &str = "https://models.home.example.org/auth/oidc/paapeos/callback";
const SECRET: &str = "0123456789abcdef0123456789abcdef0123456789abcdef";

fn options(secrets: &TempDir) -> LabOptions {
    let file = secrets.path().join("models");
    std::fs::write(&file, format!("{SECRET}\n")).unwrap();
    LabOptions {
        server: format!("public_url = \"{BASE}\"\ntrusted_proxies = [\"127.0.0.1\"]"),
        extra: format!(
            "[[apps]]\nname = \"Models\"\nurl = \"https://models.home.example.org\"\n\
             [people.ana]\nrole = \"member\"\ndisplay = \"Ana\"\naccounts = [\"ana@example.org\"]\n\
             [access.links.models]\nhousehold = \"open\"\n\
             [openid_provider.clients.models]\nname = \"Models\"\nsecret_file = {}\n\
             redirect_uris = [\"{MODELS}\"]\nlink = \"models\"\nsecond_factor = false\n",
            support::toml_string(&file.display().to_string())
        ),
        ..LabOptions::default()
    }
}

/// Carries what the application asks at the public address to where the lab
/// listens, as the reverse proxy does.
async fn carried(lab: &Lab, request: HttpRequest) -> Result<HttpResponse, reqwest::Error> {
    let (parts, body) = request.into_parts();
    let uri = parts.uri.to_string();
    let path = uri.strip_prefix(BASE).expect("only the server is asked");
    let answer = reqwest::Client::new()
        .request(parts.method, format!("{}{path}", lab.url()))
        .headers(parts.headers)
        .header("x-forwarded-proto", "https")
        .body(body)
        .send()
        .await?;
    let status = answer.status();
    let headers = answer.headers().clone();
    let mut response = http::Response::new(answer.bytes().await?.to_vec());
    *response.status_mut() = status;
    *response.headers_mut() = headers;
    Ok(response)
}

/// Where a page of the server moves on to by itself, for whoever holds
/// `cookies`.
async fn moves_on(lab: &Lab, at: &str, cookies: &str) -> String {
    let path = at.strip_prefix(BASE).unwrap_or(at);
    let answer = reqwest::Client::new()
        .get(format!("{}{path}", lab.url()))
        .header("x-forwarded-proto", "https")
        .header("cookie", cookies)
        .send()
        .await
        .unwrap();
    let to = answer.headers().get("refresh").cloned();
    let page = answer.text().await.unwrap();
    let to = to.unwrap_or_else(|| panic!("{path}: {page}\n{}", lab.server_log()));
    to.to_str().unwrap().strip_prefix("0;url=").unwrap().into()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_application_signs_somebody_in_and_again_after_a_restart() {
    let secrets = TempDir::new("openid-secrets");
    let mut lab = Lab::start_with("openid", options(&secrets)).await;
    let ana = browser_of(&lab, "ana").await;
    let mut keys = Vec::new();
    for _ in 0..2 {
        let wire = |request| carried(&lab, request);
        let issuer = IssuerUrl::new(BASE.into()).unwrap();
        let metadata = CoreProviderMetadata::discover_async(issuer, &wire)
            .await
            .unwrap_or_else(|error| panic!("{error:?}\n{}", lab.server_log()));
        keys.push(serde_json::to_string(metadata.jwks()).unwrap());
        let client = CoreClient::from_provider_metadata(
            metadata,
            ClientId::new("models".into()),
            Some(ClientSecret::new(SECRET.into())),
        )
        .set_redirect_uri(RedirectUrl::new(MODELS.into()).unwrap());
        let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
        let (url, state, nonce) = client
            .authorize_url(
                CoreAuthenticationFlow::AuthorizationCode,
                CsrfToken::new_random,
                Nonce::new_random,
            )
            .add_scope(Scope::new("email".into()))
            .set_pkce_challenge(challenge)
            .url();
        // The browser comes from the application, without its cookie, and then
        // from the server, with it.
        let again = moves_on(&lab, url.as_str(), "").await;
        let back = moves_on(&lab, &again, &ana).await;
        let back = back.strip_prefix(&format!("{MODELS}?")).unwrap();
        let told: BTreeMap<&str, &str> = back
            .split('&')
            .map(|pair| pair.split_once('=').unwrap())
            .collect();
        assert_eq!(told["state"], state.secret());
        let answer = client
            .exchange_code(AuthorizationCode::new(told["code"].into()))
            .unwrap()
            .set_pkce_verifier(verifier)
            .request_async(&wire)
            .await
            .unwrap_or_else(|error| panic!("{error:?}\n{}", lab.server_log()));
        let claims = answer.id_token().unwrap();
        let claims = claims.claims(&client.id_token_verifier(), &nonce).unwrap();
        assert_eq!(claims.subject().as_str(), "ana");
        assert_eq!(claims.email().unwrap().as_str(), "ana@example.org");
        let access = answer.access_token().clone();
        let who: openidconnect::core::CoreUserInfoClaims = client
            .user_info(access, Some(claims.subject().clone()))
            .unwrap()
            .request_async(&wire)
            .await
            .unwrap();
        assert_eq!(who.email().unwrap().as_str(), "ana@example.org");
        lab.restart().await;
    }
    assert_eq!(keys[0], keys[1], "the keys outlive a restart");
    let entries = lab.audit().await;
    let entries: Vec<_> = entries
        .iter()
        .filter(|event| event.action == "openid.enter")
        .map(|event| {
            (
                event.actor.as_str(),
                event.target.contains("Models (models)"),
            )
        })
        .collect();
    assert_eq!(entries, [("ana", true), ("ana", true)]);
    assert!(!lab.server_log().contains(SECRET));
}
