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
