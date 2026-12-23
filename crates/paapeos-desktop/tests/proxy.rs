//! The program's proxy against a real paapeOS router with the shell on:
//! the page, its script and the API come through with the device's
//! credential, and a revoked credential is reported.

use paapeos_app::Service;
use paapeos_client::Url;
use paapeos_core::config::Config;
use paapeos_core::presentation::i18n::I18n;
use paapeos_core::presentation::ui::Command;
use paapeos_desktop::links::{CHANGE_SERVER, SIGN_OUT};
use paapeos_desktop::proxy::{local_origin, Incoming, Proxy, SERVER_HEADER};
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
        .with_audit(store.clone())
        .with_study(store.clone());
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
    // The two links the program answers itself.
    for path in [SIGN_OUT, CHANGE_SERVER] {
        assert!(body.contains(&format!("href=\"{path}\"")), "{path}");
    }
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
    assert!(!proxy.forward(get("/api/v1/whoami")).await.refused);
}

#[tokio::test]
async fn what_the_server_refuses_is_reported_with_a_credential_or_without() {
    let url = serve().await;
    let proxy = proxy(&url, Some("paapeos_device_gone_0123"));
    let answer = proxy.forward(get("/api/v1/sessions")).await;
    assert_eq!(answer.status, 401);
    assert!(answer.refused);
    // Without one too: the server may have begun to ask for a sign-in.
    let anonymous = self::proxy(&url, None);
    let answer = anonymous.forward(get("/api/v1/sessions")).await;
    assert_eq!(answer.status, 401);
    assert!(answer.refused);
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
    // And the shell can tell it from a service the server could not reach.
    let away = (SERVER_HEADER.to_string(), "away".to_string());
    assert!(answer.headers.contains(&away), "{:?}", answer.headers);
}

#[tokio::test]
async fn a_command_of_the_shell_is_carried_out_and_audited() {
    let url = serve().await;
    let proxy = proxy(&url, Some(OPERATOR));
    let page = proxy.forward(get("/shell")).await;
    let body = String::from_utf8(page.body).unwrap();
    assert!(body.contains("name=\"paapeos-bearer\""), "{body}");
    assert!(!body.contains(OPERATOR));
    // As the shell's script sends a button: no CSRF token, no cookie.
    let command = serde_json::json!({
        "command": Command::call("study_new_deck", serde_json::json!({})),
        "fields": { "name": "Birds" },
    });
    let answer = proxy
        .forward(Incoming {
            method: "POST".into(),
            path: "/api/v1/commands".into(),
            headers: vec![("Content-Type".into(), "application/json".into())],
            body: command.to_string().into_bytes(),
        })
        .await;
    assert_eq!(answer.status, 200, "{:?}", String::from_utf8(answer.body));
    let audit = proxy.forward(get("/api/v1/audit")).await;
    assert_eq!(audit.status, 200);
    let audit = String::from_utf8(audit.body).unwrap();
    assert!(audit.contains("study.deck.create"), "{audit}");
    assert!(audit.contains("owner"), "{audit}");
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

/// A server that sends every request elsewhere: to `to`, a path on another
/// host, or one of its own.
async fn redirecting(to: &'static str) -> String {
    let app = axum::Router::new().fallback(move || async move {
        (
            axum::http::StatusCode::FOUND,
            [(axum::http::header::LOCATION, to)],
        )
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{address}/")
}

#[tokio::test]
async fn a_redirect_is_never_followed_with_the_credential() {
    // Another host that counts what reaches it, and what it was sent.
    let reached = Arc::new(std::sync::Mutex::new(Vec::<Option<String>>::new()));
    let seen = reached.clone();
    let other = axum::Router::new().fallback(move |headers: axum::http::HeaderMap| {
        let seen = seen.clone();
        async move {
            let authorization = headers
                .get(axum::http::header::AUTHORIZATION)
                .and_then(|value| value.to_str().ok())
                .map(String::from);
            seen.lock().unwrap().push(authorization);
            "stolen"
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let other_address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, other).await.unwrap() });
    let elsewhere: &'static str =
        Box::leak(format!("http://{other_address}/collect?x=1").into_boxed_str());

    let url = redirecting(elsewhere).await;
    let proxy = proxy(&url, Some(OPERATOR));
    for method in ["GET", "POST"] {
        let answer = proxy
            .forward(Incoming {
                method: method.into(),
                path: "/api/v1/whoami".into(),
                headers: Vec::new(),
                body: b"{}".to_vec(),
            })
            .await;
        // The page gets the redirect as it came, to a host that is not the
        // local origin, and the program itself never went there.
        assert_eq!(answer.status, 302, "{method}");
        assert!(
            answer
                .headers
                .contains(&("location".to_string(), elsewhere.to_string())),
            "{method}: {:?}",
            answer.headers
        );
        assert_ne!(answer.body, b"stolen".to_vec());
    }
    assert!(
        reached.lock().unwrap().is_empty(),
        "{:?}",
        reached.lock().unwrap()
    );

    // A redirect to the server's own page comes back on the local origin.
    let own = redirecting("/shell?from=x").await;
    let answer = self::proxy(&own, Some(OPERATOR)).forward(get("/")).await;
    assert_eq!(answer.status, 302);
    assert!(answer.headers.contains(&(
        "location".to_string(),
        format!("{}shell?from=x", local_origin())
    )));
}
