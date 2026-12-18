//! The program's proxy against a real paapeOS router with the shell on:
//! the page, its script and the API come through with the device's
//! credential, and a revoked credential is reported.

use paapeos_app::Service;
use paapeos_client::Url;
use paapeos_core::config::Config;
use paapeos_core::presentation::i18n::I18n;
use paapeos_desktop::proxy::{local_origin, Incoming, Proxy};
use paapeos_store::MemoryStore;
use paapeos_web::auth::{hash_token, Auth, AuthSettings};
use paapeos_web::{router, AppState, ServerSettings};
use std::sync::Arc;
use std::time::Duration;

const OPERATOR: &str = "paapeos_operator-token-0123456789abcdef";

async fn serve() -> String {
    let settings: AuthSettings = toml::from_str(&format!(
        "mode = \"token\"\n[[tokens]]\nname = \"owner\"\nrole = \"operator\"\nsha256 = \"{}\"\n",
        hash_token(OPERATOR)
    ))
    .unwrap();
    let store = Arc::new(MemoryStore::default());
    let service = Service::new(Default::default(), Vec::new(), Duration::from_millis(500))
        .with_audit(store.clone());
    let app = router(AppState {
        service: Arc::new(service),
        adapters: Vec::new(),
        config: Config::default(),
        server: ServerSettings {
            shell: true,
            ..ServerSettings::default()
        },
        auth: Auth::from_settings(&settings)
            .unwrap()
            .with_sessions(store.clone(), store, true),
        i18n: I18n::load().unwrap(),
        sections: paapeos_core::sections::SectionCatalog::default(),
        version: "test",
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{address}/")
}

fn get(path: &str) -> Incoming {
    Incoming {
        method: "GET".into(),
        path: path.into(),
        headers: vec![
            ("Accept".into(), "*/*".into()),
            ("Cookie".into(), "paapeos_session=not-ours".into()),
        ],
        body: Vec::new(),
    }
}

fn proxy(url: &str, credential: Option<&str>) -> Proxy {
    let proxy = Proxy::new(
        Url::parse(url).unwrap(),
        local_origin(),
        None,
        Duration::from_secs(5),
    )
    .unwrap()
    .without_system_proxy();
    proxy.set_credential(credential.map(Into::into));
    proxy
}

#[tokio::test]
async fn the_shell_and_the_api_come_through_with_the_credential() {
    let url = serve().await;
    let proxy = proxy(&url, Some(OPERATOR));

    let page = proxy.forward(get("/shell")).await;
    assert_eq!(page.status, 200);
    let body = String::from_utf8(page.body).unwrap();
    assert!(body.contains("/shell/assets/shell.js"), "{body}");
    assert!(page
        .headers
        .iter()
        .all(|(name, _)| name != "set-cookie" && name != "content-length"));

    let script = proxy.forward(get("/shell/assets/shell.js")).await;
    assert_eq!(script.status, 200);
    assert!(script
        .headers
        .iter()
        .any(|(name, value)| name == "content-type" && value.contains("javascript")));

    let me = proxy.forward(get("/api/v1/whoami")).await;
    assert_eq!(me.status, 200);
    let me: serde_json::Value = serde_json::from_slice(&me.body).unwrap();
    assert_eq!(me["name"], "owner");
    assert!(!proxy.forward(get("/api/v1/whoami")).await.revoked);
}

#[tokio::test]
async fn a_credential_the_server_refuses_is_reported_as_revoked() {
    let url = serve().await;
    let proxy = proxy(&url, Some("paapeos_device_gone_0123"));
    let answer = proxy.forward(get("/api/v1/sessions")).await;
    assert_eq!(answer.status, 401);
    assert!(answer.revoked);
    // Without a credential, a refusal is only a refusal.
    let anonymous = self::proxy(&url, None);
    let answer = anonymous.forward(get("/api/v1/sessions")).await;
    assert_eq!(answer.status, 401);
    assert!(!answer.revoked);
}

#[tokio::test]
async fn writes_carry_their_body() {
    let url = serve().await;
    let proxy = proxy(&url, Some(OPERATOR));
    let answer = proxy
        .forward(Incoming {
            method: "POST".into(),
            path: "/api/v1/shell/themes/check".into(),
            headers: vec![("Content-Type".into(), "application/json".into())],
            body: br#"{"format":"paapeos.theme"}"#.to_vec(),
        })
        .await;
    // The server read the body: it answers about the theme, not about a
    // missing one.
    assert_ne!(answer.status, 401);
    assert_ne!(answer.status, 502);
    assert!(!answer.body.is_empty());
    // A server that is not there is a page that says so, never a panic.
    let gone = self::proxy("http://127.0.0.1:9/", None);
    let answer = gone.forward(get("/shell")).await;
    assert_eq!(answer.status, 502);
}

#[tokio::test]
async fn bodies_are_bounded_both_ways() {
    let url = serve().await;
    let proxy = proxy(&url, Some(OPERATOR)).with_limit(4096);
    // The shell's script is far larger than four kilobytes.
    let answer = proxy.forward(get("/shell/assets/shell.js")).await;
    assert_eq!(answer.status, 502);
    assert!(answer.body.len() < 4096);
    let small = proxy.forward(get("/api/v1/whoami")).await;
    assert_eq!(small.status, 200);
    let too_big = proxy
        .forward(Incoming {
            method: "PUT".into(),
            path: "/api/v1/shell/prefs".into(),
            headers: vec![("Content-Type".into(), "application/json".into())],
            body: vec![b' '; 5000],
        })
        .await;
    assert_eq!(too_big.status, 413);
}
