//! A page of an application is many files, and the reverse proxy asks about
//! each (ADR 85): 10 000 checks against a state file on disk, on one
//! worker, with the 95th percentile and the memory they took. Alone in its
//! file, so that nothing else runs in this process.

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{header, Request, StatusCode};
use axum::Router;
use paapeos_app::kept_sessions::KeptSessions;
use paapeos_app::{Providers, Service};
use paapeos_core::config::Config;
use paapeos_core::presentation::i18n::I18n;
use paapeos_core::sections::SectionCatalog;
use paapeos_store::RedbStore;
use paapeos_web::auth::{hash_token, Auth, AuthSettings};
use paapeos_web::{router, AppState, ServerSettings};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tower::ServiceExt;

const TOKEN: &str = "paapeos_viewer-token-0123456789abcdef";
const HOST: &str = "wiki.home.example.org";
const CHECKS: usize = 10_000;

fn server(path: &std::path::Path) -> Router {
    let settings: AuthSettings = toml::from_str(&format!(
        "mode = \"token\"\n[[tokens]]\nname = \"eva\"\nrole = \"viewer\"\nsha256 = \"{}\"\n",
        hash_token(TOKEN)
    ))
    .unwrap();
    let store = Arc::new(RedbStore::open(path).unwrap());
    let auth = Auth::from_settings(&settings)
        .unwrap()
        .with_sessions(
            Arc::new(KeptSessions::new(store.clone())),
            store.clone(),
            true,
        )
        .with_passes(store.clone(), store);
    let config = Config::from_toml(&format!(
        "[[apps]]\nname = \"Wiki\"\nurl = \"https://{HOST}\"\n\
         [forward_auth.apps.wiki]\nhost = \"{HOST}\"\nlink = \"wiki\"\nidentity_headers = true\n"
    ))
    .unwrap();
    router(AppState {
        service: Arc::new(Service::new(
            Providers::default(),
            Vec::new(),
            Duration::from_secs(1),
        )),
        adapters: Vec::new(),
        config,
        server: ServerSettings {
            public_url: Some("https://paapeos.home.example.org".into()),
            trusted_proxies: vec![paapeos_core::exposure::Network::parse("192.0.2.10").unwrap()],
            ..ServerSettings::default()
        },
        auth,
        i18n: I18n::load().unwrap(),
        sections: SectionCatalog::default(),
        version: "test",
    })
}

fn question(uri: &str, cookie: &str, page: bool) -> Request<Body> {
    let (mode, dest) = if page {
        ("navigate", "document")
    } else {
        ("no-cors", "image")
    };
    Request::builder()
        .uri("/forward-auth")
        .header("x-forwarded-method", "GET")
        .header("x-forwarded-proto", "https")
        .header("x-forwarded-host", HOST)
        .header("x-forwarded-uri", uri)
        .header("sec-fetch-mode", mode)
        .header("sec-fetch-dest", dest)
        .header(header::COOKIE, cookie)
        .extension(ConnectInfo(SocketAddr::from(([192, 0, 2, 10], 1))))
        .body(Body::empty())
        .unwrap()
}

/// The `name=value` of the first cookie of `response` that has a value.
fn cookie(response: &axum::response::Response) -> String {
    let value = response.headers().get(header::SET_COOKIE).unwrap();
    let value = value.to_str().unwrap();
    value.split(';').next().unwrap().to_string()
}

/// Kilobytes of memory in use, where the system says so.
fn memory() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))?;
    line.trim().split(' ').next()?.parse().ok()
}

#[tokio::test(flavor = "current_thread")]
async fn ten_thousand_checks_are_answered_from_memory() {
    let path =
        std::env::temp_dir().join(format!("paapeos-forward-auth-{}.redb", std::process::id()));
    let router = server(&path);
    let send = |request: Request<Body>| {
        let router = router.clone();
        async move { router.oneshot(request).await.unwrap() }
    };

    // In, the way a browser gets there.
    let signed_in = send(
        Request::post("/login")
            .header("content-type", "application/x-www-form-urlencoded")
            .body(Body::from(format!("token={TOKEN}")))
            .unwrap(),
    )
    .await;
    let session = cookie(&signed_in);
    let sent = send(question("/", "", true)).await;
    assert_eq!(sent.status(), StatusCode::FOUND);
    let attempt = cookie(&sent);
    let to = sent.headers()[header::LOCATION].to_str().unwrap();
    let to = to.strip_prefix("https://paapeos.home.example.org").unwrap();
    let ready = send(
        Request::get(to)
            .header(header::COOKIE, session)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    let enter = ready.headers()["refresh"].to_str().unwrap();
    let enter = enter.split_once(HOST).unwrap().1;
    let entered = send(question(enter, &attempt, true)).await;
    assert_eq!(entered.status(), StatusCode::FOUND);
    let pass = cookie(&entered);

    let mut took = Vec::with_capacity(CHECKS);
    let mut before = None;
    for number in 0..CHECKS + 1_000 {
        if number == 1_000 {
            before = memory();
        }
        let request = question(&format!("/files/{number}.png"), &pass, false);
        let started = Instant::now();
        let answer = send(request).await;
        if number >= 1_000 {
            took.push(started.elapsed());
        }
        assert_eq!(answer.status(), StatusCode::OK);
    }
    took.sort_unstable();
    let (half, most) = (took[CHECKS / 2], took[CHECKS * 95 / 100]);
    println!("{CHECKS} checks: median {half:?}, 95th percentile {most:?}");
    assert!(most < Duration::from_millis(5), "{most:?}");
    if let (Some(before), Some(after)) = (before, memory()) {
        let grown = after.saturating_sub(before);
        println!("memory grew by {grown} kB");
        assert!(grown < 2_048, "{grown} kB");
    }
    drop(router);
    let _ = std::fs::remove_file(path);
}
