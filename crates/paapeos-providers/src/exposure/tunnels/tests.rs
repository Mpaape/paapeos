use super::*;
use axum::http::{header, HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::Router;
use serde_json::json;

/// An ingress rule as `ingress.Rule` of `cloudflared` marshals it.
fn rule(hostname: &str, path: Option<&str>, service: &str, access: bool) -> Value {
    let mut origin = json!({
        "connectTimeout": 30,
        "noTLSVerify": false,
        "access": { "teamName": "", "audTag": null },
    });
    if access {
        origin["access"] = json!({ "required": true, "teamName": "house", "audTag": ["a"] });
    }
    json!({
        "hostname": hostname,
        "path": path,
        "service": service,
        "Handlers": null,
        "originRequest": origin,
    })
}

/// `GET /config` as `Orchestrator.GetVersionedConfigJSON` writes it.
fn config(ingress: &[Value]) -> Value {
    json!({
        "version": 3,
        "config": { "ingress": ingress, "warp-routing": {}, "originRequest": {} },
    })
}

/// `GET /api/status` of a frp client: `model.StatusResp`.
fn status() -> Value {
    let proxy = |name: &str, kind: &str, state: &str, local: &str, plugin: &str, remote: &str| {
        json!({
            "name": name, "type": kind, "status": state, "err": "",
            "local_addr": local, "plugin": plugin, "remote_addr": remote,
        })
    };
    json!({
        "http": [
            proxy("wiki", "http", "running", "192.0.2.21:80", "",
                  "wiki.example.org,WIKI2.example.org:8080"),
            proxy("broken", "http", "start error", "192.0.2.22:80", "", ""),
        ],
        "https": [proxy("files", "https", "running", "", "https2http", "files.example.org")],
        "tcp": [
            proxy("ssh", "tcp", "running", "127.0.0.1:22", "", "frp.example.org:6000"),
            proxy("v6", "tcp", "running", "[2001:db8::2]:25", "", "2001:db8::1:6001"),
        ],
        "stcp": [proxy("private", "stcp", "running", "192.0.2.23:80", "", "")],
    })
}

fn named<'a>(published: &'a Published, name: &str) -> &'a Route {
    let of = |r: &&Route| r.name == name;
    published.routes.iter().find(of).expect(name)
}

fn names(published: &Published) -> Vec<&str> {
    published.routes.iter().map(|r| r.name.as_str()).collect()
}

#[test]
fn each_host_name_of_cloudflared_is_a_route_to_the_internet() {
    let body = config(&[
        rule("Wiki.example.org", None, "http://192.0.2.21:3000", false),
        rule(
            "files.example.org",
            None,
            "https://files.home.example.org",
            true,
        ),
        rule(
            "app.example.org",
            Some("^/api"),
            "http://localhost:8080",
            true,
        ),
        rule("app.example.org", None, "ssh://192.0.2.22:22", false),
        rule("app.example.org", Some("^/no"), "http_status:403", false),
        rule("sock.example.org", None, "unix:/run/app.sock", false),
        rule("", None, "http://192.0.2.99:80", false),
        rule("gone.example.org", None, "http_status:404", false),
        rule("", None, "http_status:404", false),
    ]);
    let published = parse_cloudflared(&body, "192.0.2.10".parse().ok()).unwrap();
    assert_eq!(
        names(&published),
        [
            "app.example.org",
            "files.example.org",
            "sock.example.org",
            "wiki.example.org",
            "any host name"
        ]
    );
    // The rule without a host name sends every other name to a service;
    // the one that answers a status is none of its own.
    let any = named(&published, "any host name");
    assert!(any.hosts.is_empty());
    assert_eq!(any.backends, ["192.0.2.99:80"]);
    assert_eq!(
        (any.kind, any.public, any.sign_in),
        (RouteKind::Tunnel, Some(true), None)
    );
    let wiki = named(&published, "wiki.example.org");
    assert_eq!(wiki.hosts, ["wiki.example.org"]);
    assert_eq!(wiki.backends, ["192.0.2.21:3000"]);
    assert_eq!(
        (wiki.kind, wiki.public, wiki.sign_in),
        (RouteKind::Tunnel, Some(true), None)
    );
    // The port of the scheme, and Access required by every rule.
    let files = named(&published, "files.example.org");
    assert_eq!(files.backends, ["files.home.example.org:443"]);
    assert_eq!(files.sign_in, Some(true));
    // One rule without it is a way in; `localhost` is the daemon's machine.
    let app = named(&published, "app.example.org");
    assert_eq!(app.backends, ["192.0.2.10:8080", "192.0.2.22:22"]);
    assert_eq!(app.sign_in, None);
    assert!(named(&published, "sock.example.org").backends.is_empty());

    let elsewhere = parse_cloudflared(&body, None).unwrap();
    assert_eq!(
        named(&elsewhere, "app.example.org").backends,
        ["192.0.2.22:22", "localhost:8080"]
    );
}

#[test]
fn a_tunnel_that_sends_every_name_somewhere_is_a_way_in() {
    // `--url`: one rule of no host, and a version of its own.
    let mut body = config(&[rule("", None, "http://localhost:8080", true)]);
    body["version"] = json!(-1);
    let published = parse_cloudflared(&body, "192.0.2.10".parse().ok()).unwrap();
    assert_eq!(names(&published), ["any host name"]);
    let any = named(&published, "any host name");
    assert_eq!(any.backends, ["192.0.2.10:8080"]);
    assert_eq!((any.public, any.sign_in), (Some(true), Some(true)));

    // Several such rules are one route; one without Access opens it.
    let body = config(&[
        rule("*", Some("^/a"), "http://192.0.2.21:80", true),
        rule("", None, "http://192.0.2.22:80", false),
    ]);
    let published = parse_cloudflared(&body, None).unwrap();
    assert_eq!(names(&published), ["any host name"]);
    let any = named(&published, "any host name");
    assert_eq!(any.backends, ["192.0.2.21:80", "192.0.2.22:80"]);
    assert_eq!(any.sign_in, None);

    // A status, a socket and the built-in page send nowhere.
    for service in ["http_status:404", "unix:/run/app.sock", "hello_world"] {
        let body = config(&[rule("", None, service, false)]);
        let published = parse_cloudflared(&body, None).unwrap();
        assert!(published.routes.is_empty(), "{service}");
    }
}

#[test]
fn another_answer_is_unreadable_never_no_routes() {
    for body in [
        json!({}),
        json!([]),
        json!({ "hostname": "" }),
        json!({ "version": 1 }),
        json!({ "version": 1, "config": {} }),
        json!({ "config": { "ingress": [] } }),
        config(&[json!({ "hostname": "wiki.example.org" })]),
        config(&[json!("wiki.example.org")]),
    ] {
        let read = parse_cloudflared(&body, None);
        assert!(matches!(read, Err(ProviderError::Invalid(_))), "{body}");
    }
    for body in [
        json!([]),
        json!({ "status": "ok" }),
        json!({ "tcp": {} }),
        json!({ "tcp": [{ "name": "ssh" }] }),
    ] {
        let read = parse_frp(&body, None);
        assert!(matches!(read, Err(ProviderError::Invalid(_))), "{body}");
    }
    // A client that is not connected has no proxy open.
    assert!(parse_frp(&json!({}), None).unwrap().routes.is_empty());
}

#[test]
fn running_proxies_of_frp_are_routes() {
    let published = parse_frp(&status(), "192.0.2.10".parse().ok()).unwrap();
    assert_eq!(names(&published), ["files", "ssh", "v6", "wiki"]);
    let wiki = named(&published, "wiki");
    assert_eq!(wiki.hosts, ["wiki.example.org", "wiki2.example.org"]);
    assert_eq!(wiki.backends, ["192.0.2.21:80"]);
    assert_eq!(
        (wiki.kind, wiki.public, wiki.sign_in),
        (RouteKind::Tunnel, None, None)
    );
    assert!(wiki.addresses.is_empty());
    let ssh = named(&published, "ssh");
    assert!(ssh.hosts.is_empty());
    assert_eq!(ssh.addresses, ["frp.example.org:6000"]);
    assert_eq!(ssh.backends, ["192.0.2.10:22"]);
    let v6 = named(&published, "v6");
    assert_eq!(v6.addresses, ["[2001:db8::1]:6001"]);
    assert_eq!(v6.backends, ["[2001:db8::2]:25"]);
    let files = named(&published, "files");
    assert_eq!(files.hosts, ["files.example.org"]);
    assert!(files.backends.is_empty(), "a plugin has no local address");

    let elsewhere = parse_frp(&status(), None).unwrap();
    assert_eq!(named(&elsewhere, "ssh").backends, ["localhost:22"]);
}

/// The address a fake of the two daemons answers on.
async fn serve(router: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    url
}

/// `cloudflared`'s metrics server, and frp's client, whose API asks for
/// `ana` and `secret`.
async fn daemon(uri: Uri, headers: HeaderMap) -> Response {
    match uri.path() {
        "/config" => axum::Json(config(&[rule(
            "wiki.example.org",
            None,
            "http://localhost:3000",
            false,
        )]))
        .into_response(),
        "/api/status" => {
            let signed = headers
                .get(header::AUTHORIZATION)
                .is_some_and(|v| v == "Basic YW5hOnNlY3JldA==");
            if signed {
                axum::Json(status()).into_response()
            } else {
                StatusCode::UNAUTHORIZED.into_response()
            }
        }
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

#[tokio::test]
async fn both_daemons_are_asked_where_they_answer() {
    let url = serve(Router::new().fallback(daemon)).await;
    let http = Client::new();
    let tunnel = Cloudflared::new(http.clone(), &format!("{url}/"), "192.0.2.10".parse().ok());
    let published = tunnel.published().await.unwrap();
    assert_eq!(published.routes[0].backends, ["192.0.2.10:3000"]);

    let password = std::env::temp_dir().join(format!("paapeos-frp-{}", std::process::id()));
    std::fs::write(&password, "secret\n").unwrap();
    let login = Login {
        username: Some("ana".into()),
        token_file: Some(password.clone()),
    };
    let client = Frp::new(http.clone(), &url, login, None);
    let published = client.published().await;
    std::fs::remove_file(&password).unwrap();
    assert_eq!(published.unwrap().routes.len(), 4);

    let anonymous = Frp::new(http.clone(), &url, Login::default(), None);
    let refused = anonymous.published().await;
    assert!(
        matches!(refused, Err(ProviderError::Unauthorized(_))),
        "{refused:?}"
    );
    // A metrics server without the route.
    let bare = serve(Router::new()).await;
    assert!(Cloudflared::new(http, &bare, None)
        .published()
        .await
        .is_err());
}
