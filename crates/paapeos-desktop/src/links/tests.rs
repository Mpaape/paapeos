use super::*;
use paapeos_core::model::{AppSource, Health};
use paapeos_core::service::ServiceInfo;

fn url(text: &str) -> Url {
    Url::parse(text).unwrap()
}

fn service(id: &str, name: &str, adapter: &str, address: Option<&str>) -> ServiceStatus {
    ServiceStatus {
        service: ServiceInfo {
            id: id.into(),
            name: name.into(),
            adapter: adapter.into(),
            capabilities: Vec::new(),
            modules: Vec::new(),
            url: address.map(Into::into),
            runs_on: None,
            health_url: None,
        },
        health: Health::Up,
    }
}

fn app(name: &str, address: &str) -> App {
    App {
        name: name.into(),
        url: address.into(),
        category: "Media".into(),
        source: AppSource::Declared,
        health: Health::Up,
    }
}

fn lab() -> (Url, Url, Declared) {
    let server = url("https://paapeos.homelab.example/");
    let local = url("paapeos://localhost/");
    let declared = Declared::from_lists(
        &server,
        &[
            service(
                "grafana",
                "Grafana",
                "grafana",
                Some("https://grafana.homelab.example"),
            ),
            service(
                "code",
                "Forgejo",
                "forgejo",
                Some("https://homelab.example/git/"),
            ),
            service("bare", "No address", "prometheus", None),
            service(
                "odd",
                "Odd",
                "prometheus",
                Some("ftp://files.homelab.example"),
            ),
            service(
                "creds",
                "With a password",
                "prometheus",
                Some("https://user:secret@metrics.homelab.example"),
            ),
            service(
                "self",
                "paapeOS",
                "paapeos",
                Some("https://paapeos.homelab.example/"),
            ),
        ],
        &[app(
            "Media Server",
            "http://media.homelab.example:32400/web",
        )],
    );
    (server, local, declared)
}

fn opens_in_window(destination: &Destination) -> Option<(&str, &str)> {
    match destination {
        Destination::App { app, address } => Some((app.name.as_str(), address.as_str())),
        _ => None,
    }
}

#[test]
fn a_declared_service_opens_in_a_window_of_its_own() {
    let (server, local, declared) = lab();
    let to = decide(
        "https://grafana.homelab.example/d/abc?x=1",
        &server,
        &local,
        &declared,
    );
    assert_eq!(
        opens_in_window(&to),
        Some(("Grafana", "https://grafana.homelab.example/d/abc?x=1"))
    );
    let app = decide(
        "http://media.homelab.example:32400/web/index.html",
        &server,
        &local,
        &declared,
    );
    assert_eq!(
        opens_in_window(&app).map(|(name, _)| name),
        Some("Media Server")
    );
}

#[test]
fn only_the_declared_path_and_origin_count() {
    let (server, local, declared) = lab();
    // Another path on the same host is not the service the server declared.
    for address in [
        "https://homelab.example/other",
        "https://homelab.example/gitlab",
        "http://grafana.homelab.example/",
        "https://grafana.homelab.example:8443/",
        "http://media.homelab.example/web",
        "https://evil.example/https://grafana.homelab.example/",
        "https://grafana.homelab.example.evil.example/",
    ] {
        assert!(
            matches!(
                decide(address, &server, &local, &declared),
                Destination::Browser(_)
            ),
            "{address}"
        );
    }
    assert_eq!(
        opens_in_window(&decide(
            "https://homelab.example/git/me/repo",
            &server,
            &local,
            &declared
        ))
        .map(|(name, _)| name),
        Some("Forgejo")
    );
    assert_eq!(
        opens_in_window(&decide(
            "https://HOMELAB.example/git",
            &server,
            &local,
            &declared
        ))
        .map(|(name, _)| name),
        Some("Forgejo")
    );
}

#[test]
fn what_the_server_does_not_declare_is_never_a_window() {
    let (server, local, declared) = lab();
    for address in [
        "ftp://files.homelab.example/",
        "https://metrics.homelab.example/",
    ] {
        assert!(
            opens_in_window(&decide(address, &server, &local, &declared)).is_none(),
            "{address}"
        );
    }
    assert!(!declared.is_empty());
    assert_eq!(declared.apps.len(), 3, "{declared:?}");
}

#[test]
fn the_servers_own_pages_stay_in_the_shell() {
    let (server, local, declared) = lab();
    assert_eq!(
        decide(
            "https://paapeos.homelab.example/device?code=BCDF-GHJK",
            &server,
            &local,
            &declared
        ),
        Destination::Shell("/device?code=BCDF-GHJK".into())
    );
    assert_eq!(
        decide("paapeos://localhost/shell", &server, &local, &declared),
        Destination::Shell("/shell".into())
    );
    // A server under a path keeps it out of what the shell asks for.
    let under_path = url("https://homelab.example/paapeos/");
    assert_eq!(
        decide(
            "https://homelab.example/paapeos/shell",
            &under_path,
            &local,
            &declared
        ),
        Destination::Shell("/shell".into())
    );
}

#[test]
fn other_schemes_are_refused_and_mail_goes_to_the_system() {
    let (server, local, declared) = lab();
    for address in [
        "file:///etc/passwd",
        "javascript:alert(1)",
        "data:text/html,x",
        "not a url",
    ] {
        assert_eq!(
            decide(address, &server, &local, &declared),
            Destination::Refused,
            "{address}"
        );
    }
    assert!(matches!(
        decide("mailto:someone@example.org", &server, &local, &declared),
        Destination::Browser(_)
    ));
    assert_eq!(
        decide("https://user:pw@example.org/", &server, &local, &declared),
        Destination::Refused
    );
}

#[test]
fn a_service_window_stays_on_its_origin_and_sends_the_rest_out() {
    let (server, local, declared) = lab();
    let grafana = declared
        .find(&url("https://grafana.homelab.example/"))
        .unwrap()
        .clone();
    assert_eq!(
        decide_in_app(
            &grafana,
            "https://grafana.homelab.example/login",
            &server,
            &local,
            &declared
        ),
        None
    );
    assert!(matches!(
        decide_in_app(
            &grafana,
            "https://example.org/docs",
            &server,
            &local,
            &declared
        ),
        Some(Destination::Browser(_))
    ));
    assert!(matches!(
        decide_in_app(
            &grafana,
            "https://paapeos.homelab.example/shell",
            &server,
            &local,
            &declared
        ),
        Some(Destination::Browser(_))
    ));
    assert_eq!(
        decide_in_app(
            &grafana,
            "paapeos://localhost/api/v1/whoami",
            &server,
            &local,
            &declared
        ),
        Some(Destination::Refused)
    );
    assert_eq!(
        opens_in_window(
            &decide_in_app(
                &grafana,
                "https://homelab.example/git/x",
                &server,
                &local,
                &declared
            )
            .unwrap()
        )
        .map(|(name, _)| name),
        Some("Forgejo")
    );
}

#[test]
fn logos_are_looked_for_under_safe_names() {
    let (_, _, declared) = lab();
    let grafana = declared
        .find(&url("https://grafana.homelab.example/"))
        .unwrap();
    assert_eq!(grafana.logo_names, vec!["grafana".to_string()]);
    let media = declared
        .find(&url("http://media.homelab.example:32400/web"))
        .unwrap();
    assert_eq!(media.logo_names, vec!["mediaserver".to_string()]);
}

#[test]
fn a_service_window_refuses_an_address_it_cannot_read() {
    let (server, local, declared) = lab();
    let grafana = declared
        .find(&url("https://grafana.homelab.example/"))
        .unwrap()
        .clone();
    for odd in ["", "not an address", "https://", "http://[::1"] {
        assert_eq!(
            decide_in_app(&grafana, odd, &server, &local, &declared),
            Some(Destination::Refused),
            "{odd:?}"
        );
    }
}

#[test]
fn a_server_path_with_doubled_slashes_never_breaks_the_rule() {
    let local = url("paapeos://localhost/");
    let nothing = Declared::default();
    let server = url("https://homelab.example/paapeos//");
    assert_eq!(
        decide("https://homelab.example/paapeos", &server, &local, &nothing),
        Destination::Shell("/".into())
    );
    assert_eq!(
        decide(
            "https://homelab.example/paapeos/shell",
            &server,
            &local,
            &nothing
        ),
        Destination::Shell("/shell".into())
    );
}

#[test]
fn windows_and_tabs_open_at_a_bounded_pace() {
    use std::time::{Duration, Instant};
    let start = Instant::now();
    let mut pace = Pace::new(3, Duration::from_secs(10));
    assert!(pace.allow(start));
    assert!(pace.allow(start + Duration::from_millis(10)));
    assert!(pace.allow(start + Duration::from_millis(20)));
    // A page that opens a fourth at once is refused, and a burst after it too.
    assert!(!pace.allow(start + Duration::from_millis(30)));
    assert!(!pace.allow(start + Duration::from_secs(9)));
    // Once the oldest leaves the span, one more may open, and only one.
    let later = start + Duration::from_millis(10_005);
    assert!(pace.allow(later));
    assert!(!pace.allow(later));
}

#[test]
fn an_address_is_told_by_its_origin_only() {
    assert_eq!(
        shown(&url(
            "https://grafana.homelab.example/d/x?token=secret#part"
        )),
        "https://grafana.homelab.example"
    );
    assert_eq!(
        shown(&url("http://127.0.0.1:18081/a?b=c")),
        "http://127.0.0.1:18081"
    );
    assert_eq!(
        shown(&url("mailto:someone@example.org?subject=x")),
        "a mailto: address"
    );
}
