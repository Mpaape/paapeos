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
