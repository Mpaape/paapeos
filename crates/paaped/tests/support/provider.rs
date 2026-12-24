//! An identity provider on the loopback interface, over real HTTP, that
//! answers as Google documents it (December 2026): it names itself in every
//! answer, lists its claims without `auth_time`, has no sign-out address,
//! and its token holds an address and no group and no user name. Whoever
//! opens its sign-in page is at once the account chosen last, as in a
//! browser with one session open there.

#![allow(dead_code)]

use axum::extract::{Form, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use ed25519_dalek::Signer as _;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

/// The client id it knows paapeOS by.
pub const CLIENT: &str = "paapeos-lab";
/// Its name on the button.
pub const NAME: &str = "Example ID";

/// Who is signed in there.
#[derive(Clone)]
struct Account {
    sub: String,
    email: String,
    verified: bool,
}

struct Shared {
    issuer: String,
    key: ed25519_dalek::SigningKey,
    account: Mutex<Account>,
    /// The nonce and the account of each code handed out.
    codes: Mutex<HashMap<String, (String, Account)>>,
    /// The queries its sign-in page was opened with.
    asked: Mutex<Vec<HashMap<String, String>>>,
}

/// The provider, running until the test ends.
pub struct Provider(Arc<Shared>);

impl Provider {
    /// Starts it on a port of its own, in a thread of its own.
    pub fn start() -> Provider {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let shared = Arc::new(Shared {
            issuer: format!("http://{}", listener.local_addr().unwrap()),
            key: ed25519_dalek::SigningKey::from_bytes(&[5; 32]),
            account: Mutex::new(Account {
                sub: String::new(),
                email: String::new(),
                verified: false,
            }),
            codes: Mutex::default(),
            asked: Mutex::default(),
        });
        let router = Router::new()
            .route("/.well-known/openid-configuration", get(metadata))
            .route("/keys", get(keys))
            .route("/authorize", get(authorize))
            .route("/token", post(token))
            .with_state(shared.clone());
        std::thread::spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(async {
                    let listener = tokio::net::TcpListener::from_std(listener).unwrap();
                    axum::serve(listener, router).await.unwrap();
                });
        });
        Provider(shared)
    }

    /// The account signed in there from now on.
    pub fn is(&self, sub: &str, email: &str, verified: bool) {
        *self.0.account.lock().unwrap() = Account {
            sub: sub.to_string(),
            email: email.to_string(),
            verified,
        };
    }

    /// The `prompt` its sign-in page was opened with last.
    pub fn last_prompt(&self) -> Option<String> {
        let asked = self.0.asked.lock().unwrap();
        asked.last()?.get("prompt").cloned()
    }

    /// `[auth.oidc]` of a server that signs people in here, with no group.
    pub fn section(&self) -> String {
        format!(
            "[auth.oidc]\nprovider_name = \"{NAME}\"\nissuer = \"{}\"\nclient_id = \"{CLIENT}\"\n",
            self.0.issuer
        )
    }
}

async fn metadata(State(shared): State<Arc<Shared>>) -> Json<Value> {
    let issuer = &shared.issuer;
    Json(json!({
        "issuer": issuer,
        "authorization_endpoint": format!("{issuer}/authorize"),
        "token_endpoint": format!("{issuer}/token"),
        "jwks_uri": format!("{issuer}/keys"),
        "response_types_supported": ["code"],
        "code_challenge_methods_supported": ["plain", "S256"],
        "authorization_response_iss_parameter_supported": true,
        "claims_supported": [
            "aud", "email", "email_verified", "exp", "family_name",
            "given_name", "iat", "iss", "name", "picture", "sub"
        ],
    }))
}

async fn keys(State(shared): State<Arc<Shared>>) -> Json<Value> {
    Json(json!({ "keys": [{
        "kty": "OKP", "crv": "Ed25519", "kid": "k1", "use": "sig",
        "x": URL_SAFE_NO_PAD.encode(shared.key.verifying_key().as_bytes()),
    }] }))
}

async fn authorize(
    State(shared): State<Arc<Shared>>,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let of = |name: &str| query.get(name).cloned().unwrap_or_default();
    if of("client_id") != CLIENT || of("code_challenge_method") != "S256" {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let code = format!("code-{}", shared.asked.lock().unwrap().len());
    let account = shared.account.lock().unwrap().clone();
    shared
        .codes
        .lock()
        .unwrap()
        .insert(code.clone(), (of("nonce"), account));
    let back = format!(
        "{}?state={}&code={code}&iss={}",
        of("redirect_uri"),
        of("state"),
        shared.issuer
    );
    shared.asked.lock().unwrap().push(query);
    Redirect::to(&back).into_response()
}

async fn token(
    State(shared): State<Arc<Shared>>,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let code = form.get("code").cloned().unwrap_or_default();
    let Some((nonce, account)) = shared.codes.lock().unwrap().remove(&code) else {
        let error = json!({ "error": "invalid_grant" });
        return (StatusCode::BAD_REQUEST, Json(error)).into_response();
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let claims = json!({
        "iss": shared.issuer, "azp": CLIENT, "aud": CLIENT,
        "sub": account.sub, "email": account.email,
        "email_verified": account.verified, "name": "Ana Souza",
        "nonce": nonce, "iat": now, "exp": now + 3600,
    });
    let signed = [json!({ "alg": "EdDSA", "kid": "k1" }), claims]
        .map(|part| URL_SAFE_NO_PAD.encode(part.to_string()))
        .join(".");
    let signature = shared.key.sign(signed.as_bytes()).to_bytes();
    Json(json!({
        "id_token": format!("{signed}.{}", URL_SAFE_NO_PAD.encode(signature)),
        "access_token": "an-access-token", "token_type": "Bearer",
    }))
    .into_response()
}
