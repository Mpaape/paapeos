use super::*;

fn url(text: &str) -> Url {
    Url::parse(text).unwrap()
}

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect()
}

#[test]
fn the_local_origin_is_the_programs_own() {
    let local = local_origin();
    if cfg!(windows) {
        assert_eq!(local.as_str(), "http://paapeos.localhost/");
    } else {
        assert_eq!(local.as_str(), "paapeos://localhost/");
    }
    assert_eq!(local.scheme(), if cfg!(windows) { "http" } else { SCHEME });
}

#[test]
fn a_local_path_goes_to_the_same_path_on_the_server() {
    let server = url("https://paapeos.homelab.example/");
    assert_eq!(
        target(&server, "/shell?x=1").unwrap().as_str(),
        "https://paapeos.homelab.example/shell?x=1"
    );
    let under = url("https://homelab.example/paapeos/");
    assert_eq!(
        target(&under, "/api/v1/whoami").unwrap().as_str(),
        "https://homelab.example/paapeos/api/v1/whoami"
    );
    // Nothing climbs out of the server's path, nor names another host.
    assert_eq!(target(&under, "/../admin"), None);
    assert_eq!(target(&under, "/%2e%2e/admin").map(|u| u.to_string()), None);
    assert_eq!(target(&server, "//evil.example/x"), None);
    assert_eq!(target(&server, "shell"), None);
}

#[test]
fn only_the_headers_a_page_needs_are_forwarded() {
    let sent = request_headers(&pairs(&[
        ("Accept", "application/json"),
        ("Content-Type", "application/json"),
        ("Accept-Language", "pt-BR"),
        ("Cookie", "paapeos_session=stolen"),
        ("Authorization", "Bearer from-a-script"),
        ("Origin", "paapeos://localhost"),
        ("Referer", "paapeos://localhost/shell"),
        ("X-Paapeos-Reason", "a script's words"),
    ]));
    assert_eq!(
        sent,
        pairs(&[
            ("accept", "application/json"),
            ("content-type", "application/json"),
            ("accept-language", "pt-BR"),
        ])
    );
}

#[test]
fn cookies_never_reach_the_webview_and_redirects_stay_local() {
    let server = url("https://homelab.example/paapeos/");
    let local = url("paapeos://localhost/");
    let answered = response_headers(
        &pairs(&[
            ("Content-Type", "text/html; charset=utf-8"),
            ("Content-Security-Policy", "default-src 'self'"),
            ("Set-Cookie", "paapeos_session=x; HttpOnly"),
            ("Strict-Transport-Security", "max-age=1"),
            ("Content-Length", "12"),
            ("Location", "/paapeos/login?next=%2Fshell"),
        ]),
        &server,
        &local,
    );
    assert_eq!(
        answered,
        pairs(&[
            ("content-type", "text/html; charset=utf-8"),
            ("content-security-policy", "default-src 'self'"),
            ("location", "paapeos://localhost/login?next=%2Fshell"),
        ])
    );
    let absolute = response_headers(
        &pairs(&[("Location", "https://homelab.example/paapeos/shell")]),
        &server,
        &local,
    );
    assert_eq!(
        absolute,
        pairs(&[("location", "paapeos://localhost/shell")])
    );
    let outside = response_headers(
        &pairs(&[("Location", "https://id.example.org/authorize?x=1")]),
        &server,
        &local,
    );
    assert_eq!(
        outside,
        pairs(&[("location", "https://id.example.org/authorize?x=1")])
    );
}

const HERE: &str = "paapeos://localhost/api/v1/whoami";

#[test]
fn only_the_shells_own_web_view_reaches_the_server() {
    let local = url("paapeos://localhost/");
    let page = pairs(&[("Accept", "*/*")]);
    assert_eq!(admit(SHELL_WEBVIEW, "GET", HERE, &page, &local), Ok(()));
    // A service's window, or any other web view, is refused whatever it sends.
    for other in ["", "service-1", "Shell", "shell "] {
        assert_eq!(
            admit(other, "GET", HERE, &page, &local),
            Err(Refusal::NotTheShell),
            "{other:?}"
        );
    }
}

#[test]
fn a_request_from_another_origin_is_refused() {
    let local = url("paapeos://localhost/");
    for fine in [
        pairs(&[("Origin", "paapeos://localhost")]),
        pairs(&[("Referer", "paapeos://localhost/shell?x=1")]),
        pairs(&[
            ("Origin", "paapeos://localhost"),
            ("Referer", "paapeos://localhost/shell"),
        ]),
    ] {
        assert_eq!(
            admit(SHELL_WEBVIEW, "GET", HERE, &fine, &local),
            Ok(()),
            "{fine:?}"
        );
    }
    for foreign in [
        pairs(&[("Origin", "https://grafana.homelab.example")]),
        pairs(&[("Origin", "null")]),
        pairs(&[("Referer", "https://grafana.homelab.example/d/x")]),
        pairs(&[
            ("Origin", "paapeos://localhost"),
            ("Referer", "https://evil.example/"),
        ]),
        pairs(&[("Origin", "paapeos://localhost.evil.example")]),
        pairs(&[("Referer", "not an address")]),
    ] {
        assert_eq!(
            admit(SHELL_WEBVIEW, "GET", HERE, &foreign, &local),
            Err(Refusal::ForeignOrigin),
            "{foreign:?}"
        );
    }
}

#[test]
fn a_write_needs_the_local_origin_to_say_it_sent_it() {
    for (local, origin) in [
        (url("paapeos://localhost/"), "paapeos://localhost"),
        (url("http://paapeos.localhost/"), "http://paapeos.localhost"),
    ] {
        let here = format!("{local}api/v1/shell/prefs");
        let from_here = pairs(&[("Origin", origin)]);
        for method in ["POST", "PUT", "PATCH", "DELETE", "post", "OPTIONS"] {
            assert_eq!(
                admit(SHELL_WEBVIEW, method, &here, &from_here, &local),
                Ok(()),
                "{method}"
            );
            // Without an Origin, or with only a Referer, nothing is changed.
            for unsigned in [
                pairs(&[]),
                pairs(&[("Referer", format!("{local}shell").as_str())]),
            ] {
                assert_eq!(
                    admit(SHELL_WEBVIEW, method, &here, &unsigned, &local),
                    Err(Refusal::NoOrigin),
                    "{method} {unsigned:?}"
                );
            }
        }
        // Reading needs neither: a navigation, an image, a stylesheet.
        for method in ["GET", "HEAD", "get"] {
            assert_eq!(admit(SHELL_WEBVIEW, method, &here, &[], &local), Ok(()));
        }
    }
}

#[test]
fn only_the_local_origin_itself_is_answered() {
    // WebView2 hands the program every `http://paapeos.*` host; only the
    // local origin's own is forwarded.
    let local = url("http://paapeos.localhost/");
    for fine in [
        "http://paapeos.localhost/shell",
        "http://PAAPEOS.localhost/shell",
        "http://paapeos.localhost:80/api/v1/whoami?x=1",
        "paapeos://localhost/api/v1/whoami",
    ] {
        assert_eq!(
            admit(SHELL_WEBVIEW, "GET", fine, &[], &local),
            Ok(()),
            "{fine}"
        );
    }
    for other in [
        "http://paapeos.example.org/api/v1/whoami",
        "http://paapeos.localhost.example.org/api/v1/whoami",
        "http://paapeos.localhost:8080/api/v1/whoami",
        "https://paapeos.localhost/api/v1/whoami",
        "http://paapeos/api/v1/whoami",
        "paapeos://example.org/api/v1/whoami",
        "paapeos://localhost.example.org/api/v1/whoami",
        "paapeos://localhost:8080/api/v1/whoami",
        "paapeos://user@localhost/api/v1/whoami",
        "",
        "not an address",
    ] {
        assert_eq!(
            admit(SHELL_WEBVIEW, "GET", other, &[], &local),
            Err(Refusal::NotTheLocalOrigin),
            "{other}"
        );
    }
    let unix = url("paapeos://localhost/");
    assert_eq!(
        admit(
            SHELL_WEBVIEW,
            "GET",
            "paapeos://elsewhere/shell",
            &[],
            &unix
        ),
        Err(Refusal::NotTheLocalOrigin)
    );
}

#[test]
fn a_web_view_request_keeps_its_method_path_headers_and_body() {
    let request = http::Request::builder()
        .method("PUT")
        .uri("paapeos://localhost/api/v1/shell/prefs?x=1")
        .header("Content-Type", "application/json")
        .header("Origin", "paapeos://localhost")
        .body(br#"{"theme":"dark"}"#.to_vec())
        .unwrap();
    let incoming = Incoming::from_http(request);
    assert_eq!(incoming.method, "PUT");
    assert_eq!(incoming.path, "/api/v1/shell/prefs?x=1");
    assert_eq!(incoming.body, br#"{"theme":"dark"}"#.to_vec());
    assert!(incoming
        .headers
        .contains(&("content-type".to_string(), "application/json".to_string())));
    let windows = http::Request::builder()
        .uri("http://paapeos.localhost/shell")
        .body(Vec::new())
        .unwrap();
    assert_eq!(Incoming::from_http(windows).path, "/shell");
}

#[test]
fn only_a_missing_page_means_the_shell_is_off() {
    assert!(shell_is_off(404));
    for other in [200, 302, 401, 403, 500, 502, 503] {
        assert!(!shell_is_off(other), "{other}");
    }
}

#[test]
fn a_range_never_asks_for_more_than_a_piece() {
    for (asked, forwarded) in [
        ("bytes=0-", Some("bytes=0-99")),
        ("bytes=250-", Some("bytes=250-349")),
        (" bytes=250- ", Some("bytes=250-349")),
        ("bytes=0-1", Some("bytes=0-1")),
        ("bytes=10-109", Some("bytes=10-109")),
        ("bytes=10-110", Some("bytes=10-109")),
        ("bytes=-40", Some("bytes=-40")),
        // Its beginning is not known before the file's size is.
        ("bytes=-101", None),
        ("bytes=0-1,5-6", None),
        ("bytes=5-1", None),
        ("bytes=-", None),
        ("bytes=a-b", None),
        ("bytes=+1-2", None),
        ("items=0-1", None),
        ("", None),
        (
            "bytes=18446744073709551615-",
            Some("bytes=18446744073709551615-18446744073709551615"),
        ),
        ("bytes=18446744073709551616-", None),
    ] {
        assert_eq!(bounded(asked, 100).as_deref(), forwarded, "{asked}");
    }
}

#[test]
fn a_range_is_forwarded_bounded_and_its_condition_only_with_it() {
    let piece = format!("bytes=5-{}", PIECE + 4);
    assert_eq!(
        request_headers(&pairs(&[("Range", "bytes=5-"), ("If-Range", "\"v1\"")])),
        pairs(&[("if-range", "\"v1\""), ("range", &piece)])
    );
    for headers in [
        pairs(&[("Range", "bytes=0-1,5-6"), ("If-Range", "\"v1\"")]),
        pairs(&[("Range", "bytes=0-1"), ("Range", "bytes=5-6")]),
        pairs(&[("If-Range", "\"v1\"")]),
    ] {
        assert_eq!(request_headers(&headers), pairs(&[]), "{headers:?}");
    }
}

#[test]
fn a_part_that_is_not_the_one_asked_for_is_none() {
    assert_eq!(answered("bytes=10-19", &["bytes 10-19/200"]), Some(10));
    assert_eq!(answered("bytes=10-19", &["bytes 10-14/15"]), Some(5));
    assert_eq!(answered("bytes=10-19", &["bytes 10-19/*"]), Some(10));
    assert_eq!(answered("bytes=-5", &["bytes 195-199/200"]), Some(5));
    for hostile in [
        "bytes 0-9/200",
        "bytes 10-20/200",
        "bytes 10-19/19",
        "bytes 19-10/200",
        "bytes 10-/200",
        "bytes -10/200",
        "bytes */200",
        "bytes 10-19",
        "bytes 10-19/x",
        "10-19/200",
        "bytes 0-18446744073709551615/*",
        "",
    ] {
        assert_eq!(answered("bytes=10-19", &[hostile]), None, "{hostile}");
    }
    assert_eq!(answered("bytes=-5", &["bytes 0-4/200"]), None);
    assert_eq!(answered("bytes=10-19", &[]), None);
    let twice = ["bytes 10-19/200", "bytes 10-19/200"];
    assert_eq!(answered("bytes=10-19", &twice), None);
}

/// The size of the film the stand-in server has, which nobody keeps.
const FILM: u64 = 200 * 1024 * 1024;

/// The byte of the film at `at`.
fn frame(at: u64) -> u8 {
    u8::try_from(at % 251).unwrap()
}

/// A server with one film, served by ranges as paapeOS does: made as it is
/// sent. `/lies` answers a range with another `Content-Range` than its part.
async fn cinema() -> Proxy {
    use axum::body::Body;
    use axum::http::{HeaderMap, Response, StatusCode};
    use axum::routing::get;

    fn part(start: u64, end: u64) -> Body {
        const CHUNK: u64 = 256 * 1024;
        let starts = (start..=end).step_by(CHUNK as usize);
        Body::from_stream(futures::stream::iter(starts.map(move |at| {
            let last = end.min(at + CHUNK - 1);
            Ok::<Vec<u8>, std::io::Error>((at..=last).map(frame).collect())
        })))
    }
    let film = |headers: HeaderMap| async move {
        let text = |name: &str| headers.get(name).and_then(|value| value.to_str().ok());
        let fresh = text("if-range").is_none_or(|tag| tag == "\"v1\"");
        let range = text("range").filter(|_| fresh).and_then(single_range);
        let answer = Response::builder()
            .header("content-type", "video/mp4")
            .header("accept-ranges", "bytes")
            .header("set-cookie", "never=forward");
        match range {
            Some((Some(start), last)) => {
                let end = last.unwrap_or(FILM - 1).min(FILM - 1);
                answer
                    .status(StatusCode::PARTIAL_CONTENT)
                    .header("content-range", format!("bytes {start}-{end}/{FILM}"))
                    .header("content-length", end - start + 1)
                    .body(part(start, end))
            }
            _ => answer
                .header("content-length", FILM)
                .body(part(0, FILM - 1)),
        }
        .unwrap()
    };
    let lies = |headers: HeaderMap| async move {
        let (said, body) = match headers["range"].to_str().unwrap() {
            // Another part than the one asked for.
            "bytes=0-9" => ("bytes 90-99/100", part(0, 9)),
            // More, and less, than it says.
            "bytes=10-19" => ("bytes 10-19/100", part(0, 99)),
            "bytes=20-29" => ("bytes 20-29/100", part(0, 4)),
            _ => ("bytes 0-0/1\t", part(0, 0)),
        };
        Response::builder()
            .status(StatusCode::PARTIAL_CONTENT)
            .header("content-range", said)
            .body(body)
            .unwrap()
    };
    let app = axum::Router::new()
        .route("/film", get(film))
        .route("/lies", get(lies));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = url(&format!("http://{}/", listener.local_addr().unwrap()));
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Proxy::new(server, local_origin(), None, Duration::from_secs(30))
        .unwrap()
        .without_system_proxy()
}

fn asking(path: &str, headers: &[(&str, &str)]) -> Incoming {
    Incoming {
        method: "GET".into(),
        path: path.into(),
        headers: pairs(headers),
        body: Vec::new(),
    }
}

#[tokio::test]
async fn a_film_far_over_the_limit_is_played_a_piece_at_a_time() {
    let proxy = cinema().await;
    let mut at = 0;
    while at < FILM {
        // As a media element asks: from here to the end.
        let range = format!("bytes={at}-");
        let answer = proxy.forward(asking("/film", &[("Range", &range)])).await;
        assert_eq!(answer.status, 206);
        let held = answer.body.len() as u64;
        assert!(held > 0 && held <= PIECE, "{held} bytes at {at}");
        assert!(answer.body.capacity() as u64 <= PIECE);
        let end = at + held - 1;
        let header = |name: &str| values(&answer.headers, name);
        assert_eq!(
            header("content-range"),
            [format!("bytes {at}-{end}/{FILM}")]
        );
        assert_eq!(header("content-length"), [held.to_string()]);
        assert_eq!(header("accept-ranges"), ["bytes"]);
        assert!(header("set-cookie").is_empty());
        assert_eq!(answer.body[0], frame(at));
        assert_eq!(*answer.body.last().unwrap(), frame(end));
        at += held;
    }
    assert_eq!(at, FILM);
}

#[tokio::test]
async fn the_clients_own_links_never_reach_the_server() {
    use crate::links::{CHANGE_SERVER, SIGN_OUT};
    let reached = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = reached.clone();
    let app = axum::Router::new().fallback(move |uri: axum::http::Uri| async move {
        seen.lock().unwrap().push(uri.path().to_string());
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = url(&format!("http://{}/", listener.local_addr().unwrap()));
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let proxy = Proxy::new(server, local_origin(), None, Duration::from_secs(5))
        .unwrap()
        .without_system_proxy();
    for path in [SIGN_OUT, CHANGE_SERVER, "/shell/client/server?x=1"] {
        assert_eq!(proxy.forward(asking(path, &[])).await.status, 404);
    }
    assert_eq!(proxy.forward(asking("/shell", &[])).await.status, 200);
    assert_eq!(*reached.lock().unwrap(), ["/shell"]);
}

#[tokio::test]
async fn a_range_whose_file_changed_is_the_whole_file_again() {
    let proxy = cinema().await;
    let same = [("Range", "bytes=0-9"), ("If-Range", "\"v1\"")];
    let answer = proxy.forward(asking("/film", &same)).await;
    assert_eq!((answer.status, answer.body.len()), (206, 10));
    // Whole, it is over the limit.
    let changed = [("Range", "bytes=0-9"), ("If-Range", "\"v2\"")];
    assert_eq!(proxy.forward(asking("/film", &changed)).await.status, 502);
}

#[tokio::test]
async fn a_file_over_the_limit_is_refused_with_what_to_do_instead() {
    let i18n = I18n::load().unwrap();
    for lang in Lang::ALL {
        let proxy = cinema().await.with_texts(Texts::new(&i18n, lang));
        let answer = proxy.forward(asking("/film", &[])).await;
        assert_eq!(answer.status, 502);
        let said = String::from_utf8(answer.body).unwrap();
        assert_eq!(said, i18n.t(lang, "desktop.forward.large"));
        assert!(said.contains(i18n.t(lang, "files.title")), "{said}");
        assert!(said.contains(i18n.t(lang, "files.download")), "{said}");
    }
}

#[tokio::test]
async fn a_web_view_sent_to_a_film_gets_a_page_that_asks_for_it_by_ranges() {
    let proxy = cinema().await;
    let path = "/film?path=a%20%22b%22&x=<1>";
    let accept = ("Accept", "text/html,application/xhtml+xml,*/*;q=0.8");
    let page = proxy.forward(asking(path, &[accept])).await;
    assert_eq!(page.status, 200);
    assert_eq!(
        values(&page.headers, "content-type"),
        ["text/html; charset=utf-8"]
    );
    let html = String::from_utf8(page.body).unwrap();
    assert!(
        html.contains("src=\"/film?path=a%20%22b%22&amp;x=&lt;1&gt;\""),
        "{html}"
    );
    assert!(html.contains("href=\"/shell\""));
    assert!(!html.contains("<script"));
}

#[tokio::test]
async fn a_part_that_is_not_what_it_says_never_reaches_the_page() {
    let proxy = cinema().await;
    for range in ["bytes=0-9", "bytes=10-19", "bytes=20-29", "bytes=30-39"] {
        let answer = proxy.forward(asking("/lies", &[("Range", range)])).await;
        assert_eq!(answer.status, 502, "{range}");
        assert!(values(&answer.headers, "content-range").is_empty());
    }
}
