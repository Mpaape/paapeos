use super::*;
use paapeos_core::model::{AppSource, Health};
use paapeos_core::service::ServiceInfo;

fn url(text: &str) -> Url {
    Url::parse(text).unwrap()
}

fn service(id: &str, name: &str, adapter: &str, address: Option<&str>) -> ServiceStatus {
    ServiceStatus {
        service: ServiceInfo {
            place: None,
            id: id.into(),
            name: name.into(),
            adapter: adapter.into(),
            capabilities: Vec::new(),
            modules: Vec::new(),
            url: address.map(Into::into),
            runs_on: None,
            health_url: None,
            url_is_page: true,
        },
        health: Health::Up,
        found: Default::default(),
        checked_at: None,
        on_purpose: false,
    }
}

fn app(name: &str, address: &str) -> App {
    App {
        place: None,
        name: name.into(),
        url: address.into(),
        category: "Media".into(),
        source: AppSource::Declared,
        health: Health::Up,
        sign_in: None,
        found: Default::default(),
        checked_at: None,
    }
}

/// A service that only the server reaches opens at the host in front of it,
/// in its own window as any other.
#[test]
fn the_host_in_front_of_a_service_is_the_service() {
    let mut wiki = service("wiki", "Wiki", "web", Some("http://wiki.media.svc:3000"));
    wiki.found.opens = Some("https://wiki.homelab.example".into());
    let server = url("https://paapeos.homelab.example/");
    let declared = Declared::from_lists(&server, &[wiki], &[]);
    let found = declared.find(&url("https://wiki.homelab.example/start"));
    assert_eq!(found.map(|app| app.name.as_str()), Some("Wiki"));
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
        "otpauth://hotp/paapeOS:Ana?secret=GEZDGNBV",
        "otpauth-migration://offline?data=x",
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

/// The page of two-step verification hands its key to the authenticator app of
/// the system; no page of a service does, and no message shows it.
#[test]
fn only_the_shell_hands_a_key_to_the_authenticator_app() {
    let (server, local, declared) = lab();
    let key = "otpauth://totp/paapeOS:Ana%20Souza?secret=GEZDGNBVGY3TQOJQ&issuer=paapeOS";
    assert_eq!(
        decide(key, &server, &local, &declared),
        Destination::Browser(url(key))
    );
    assert_eq!(shown(&url(key)), "a otpauth: address");
    let grafana = grafana_of(&declared);
    for ask in [CLICK, POPUP] {
        let step = in_service(&grafana, key, ask, &server, &local, &declared);
        assert!(
            matches!(step, Step::Cancel | Step::Open(Destination::Refused)),
            "{step:?}"
        );
    }
}

fn grafana_of(declared: &Declared) -> DeclaredApp {
    declared
        .find(&url("https://grafana.homelab.example/"))
        .unwrap()
        .clone()
}

const CLICK: Ask = Ask::Navigation(Gesture::Person);
const POPUP: Ask = Ask::NewWindow(Gesture::Person);
const SCRIPT: Ask = Ask::Navigation(Gesture::Page);

#[test]
fn a_service_window_stays_on_its_origin_and_sends_out_what_a_person_asks() {
    let (server, local, declared) = lab();
    let grafana = grafana_of(&declared);
    let step =
        |address: &str, ask: Ask| in_service(&grafana, address, ask, &server, &local, &declared);
    for ask in [CLICK, SCRIPT, Ask::Navigation(Gesture::Unknown)] {
        assert_eq!(
            step("https://grafana.homelab.example/login", ask),
            Step::Stay
        );
    }
    for address in [
        "https://example.org/docs",
        "https://paapeos.homelab.example/shell",
        "paapeos://localhost/api/v1/whoami",
    ] {
        assert_eq!(step(address, CLICK), Step::Cancel);
    }
    assert!(matches!(
        step("https://example.org/docs", POPUP),
        Step::Open(Destination::Browser(_))
    ));
    assert_eq!(
        step("paapeos://localhost/api/v1/whoami", POPUP),
        Step::Open(Destination::Refused)
    );
    match step("https://homelab.example/git/x", POPUP) {
        Step::Open(destination) => assert_eq!(
            opens_in_window(&destination).map(|(name, _)| name),
            Some("Forgejo")
        ),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_service_page_never_sends_the_person_anywhere_on_its_own() {
    let (server, local, declared) = lab();
    let grafana = grafana_of(&declared);
    let step =
        |address: &str, ask: Ask| in_service(&grafana, address, ask, &server, &local, &declared);
    // `location.href`, a meta refresh, a redirect, a frame of a third
    // party on Linux and macOS: cancelled, never handed to the browser.
    for ask in [SCRIPT, Ask::Navigation(Gesture::Unknown)] {
        for away in [
            "https://paapeos.homelab.example/api/v1/sessions/x/revoke",
            "https://example.org/phishing",
            "https://homelab.example/git/x",
            "mailto:someone@example.org?attach=/etc/passwd",
            "https://www.youtube.com/embed/x",
        ] {
            assert_eq!(step(away, ask), Step::Cancel, "{away} {ask:?}");
        }
    }
    // A window the page opens without a gesture (WebView2 says so) neither.
    let popup = Ask::NewWindow(Gesture::Page);
    assert_eq!(step("https://example.org/", popup), Step::Cancel);
    assert_eq!(
        step("https://grafana.homelab.example/x", popup),
        Step::Cancel
    );
    // One a person opens goes where a link would, and on its own origin it
    // is another window of the same service.
    assert_eq!(
        step("https://example.org/", Ask::NewWindow(Gesture::Unknown)),
        Step::Cancel
    );
    {
        let ask = POPUP;
        assert!(matches!(
            step("https://example.org/", ask),
            Step::Open(Destination::Browser(_))
        ));
        match step("https://grafana.homelab.example/d/1", ask) {
            Step::Open(Destination::App { app, address }) => {
                assert_eq!(app.name, "Grafana");
                assert_eq!(address.as_str(), "https://grafana.homelab.example/d/1");
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(step("about:blank", ask), Step::Open(Destination::Refused));
    }
}

#[test]
fn a_service_windows_own_frames_work_in_place() {
    let (server, local, declared) = lab();
    let grafana = grafana_of(&declared);
    let step = |address: &str| in_service(&grafana, address, SCRIPT, &server, &local, &declared);
    for own in [
        "about:blank",
        "about:srcdoc",
        "blob:https://grafana.homelab.example/0d6f3c9e-8c7a-4a0e-9b1e-1f2a3b4c5d6e",
    ] {
        assert_eq!(step(own), Step::Stay, "{own}");
    }
    for foreign in [
        "blob:https://example.org/0d6f3c9e-8c7a-4a0e-9b1e-1f2a3b4c5d6e",
        "blob:null/0d6f3c9e",
        "about:config",
        "data:text/html,<script>1</script>",
        "javascript:alert(1)",
    ] {
        assert_eq!(step(foreign), Step::Cancel, "{foreign}");
    }
}

#[test]
fn mail_carries_only_its_subject_and_body() {
    let (server, local, declared) = lab();
    let Destination::Browser(mail) = decide(
        "mailto:someone@example.org?subject=Hi%20there&attach=C:%5Cx&cc=a@example.org&Body=Line&bcc=b@example.org",
        &server,
        &local,
        &declared,
    ) else {
        panic!("mail goes to the system");
    };
    assert_eq!(
        mail.as_str(),
        "mailto:someone@example.org?subject=Hi%20there&Body=Line"
    );
    let Destination::Browser(bare) = decide(
        "mailto:someone@example.org?attach=/etc/passwd",
        &server,
        &local,
        &declared,
    ) else {
        panic!("mail goes to the system");
    };
    assert_eq!(bare.as_str(), "mailto:someone@example.org");
}

#[test]
fn the_windows_local_origin_is_the_shells_too() {
    let server = url("https://paapeos.homelab.example/");
    let local = url("http://paapeos.localhost/");
    let (_, _, declared) = lab();
    assert_eq!(
        decide(
            "http://paapeos.localhost/sessions?x=1",
            &server,
            &local,
            &declared
        ),
        Destination::Shell("/sessions?x=1".into())
    );
    assert_eq!(
        decide(
            "HTTP://PAAPEOS.LOCALHOST:80/shell",
            &server,
            &local,
            &declared
        ),
        Destination::Shell("/shell".into())
    );
    // Another host under the same name is not the program's origin.
    for other in [
        "http://paapeos.localhost.example.org/shell",
        "http://paapeos.localhost:8080/shell",
        "https://paapeos.localhost/shell",
        "http://evil.paapeos.localhost/shell",
    ] {
        assert!(
            matches!(
                decide(other, &server, &local, &declared),
                Destination::Browser(_)
            ),
            "{other}"
        );
    }
    let grafana = grafana_of(&declared);
    assert_eq!(
        in_service(
            &grafana,
            "http://paapeos.localhost/api/v1/whoami",
            POPUP,
            &server,
            &local,
            &declared
        ),
        Step::Open(Destination::Refused),
        "a service never reaches the shell's origin"
    );
}

#[test]
fn hosts_are_compared_as_the_engine_reads_them() {
    let server = url("https://paapeos.homelab.example/");
    let local = url("paapeos://localhost/");
    let declared = Declared::from_lists(
        &server,
        &[
            service("box", "Box", "web", Some("http://192.0.2.10:8080/")),
            service("books", "Books", "web", Some("https://bücher.example/")),
        ],
        &[],
    );
    // The same address written otherwise is the same service.
    for same in [
        "http://3221225994:8080/x",
        "http://0xC0.0.2.10:8080/x",
        "http://0300.0.2.012:8080/x",
        "http://192.0.2.10.:8080/x",
    ] {
        assert_eq!(
            opens_in_window(&decide(same, &server, &local, &declared)).map(|(n, _)| n),
            Some("Box"),
            "{same}"
        );
    }
    assert_eq!(
        opens_in_window(&decide(
            "https://xn--bcher-kva.example/shelf",
            &server,
            &local,
            &declared
        ))
        .map(|(n, _)| n),
        Some("Books")
    );
    // A look-alike is another host: the browser, never the service's window.
    for other in [
        "https://bucher.example/",
        "https://bu\u{0441}her.example/",
        "https://xn--bcher-kva.example.org/",
        "http://192.0.2.100:8080/x",
        "http://192.0.2.10:8081/x",
    ] {
        assert!(
            matches!(
                decide(other, &server, &local, &declared),
                Destination::Browser(_)
            ),
            "{other}"
        );
    }
    // The server's own host, written otherwise, is still the shell.
    assert_eq!(
        decide(
            "https://PAAPEOS.homelab.example./x",
            &server,
            &local,
            &declared
        ),
        Destination::Browser(url("https://paapeos.homelab.example./x")),
        "a trailing dot is another host for the engine's origin, so not the shell"
    );
    assert_eq!(
        decide(
            "https://PAAPEOS.HomeLab.example/x",
            &server,
            &local,
            &declared
        ),
        Destination::Shell("/x".into())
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
    let grafana = grafana_of(&declared);
    for odd in ["", "not an address", "https://", "http://[::1"] {
        for ask in [CLICK, SCRIPT, Ask::NewWindow(Gesture::Person)] {
            assert_eq!(
                in_service(&grafana, odd, ask, &server, &local, &declared),
                Step::Cancel,
                "{odd:?}"
            );
        }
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

#[test]
fn the_play_page_is_decided_by_the_id_and_the_place_of_the_app() {
    let (server, local, declared) = lab();
    let played = Destination::Play {
        computer: "tower".into(),
        app: 1,
    };
    for address in [
        "paapeos://localhost/games/computers/tower/play?app=1",
        "https://paapeos.homelab.example/games/computers/tower/play?app=1",
    ] {
        assert_eq!(decide(address, &server, &local, &declared), played);
    }
    // Nothing to start: the page itself is shown.
    for page in [
        "/games/computers/tower/play",
        "/games/computers/tower/play?app=",
        "/games/computers/tower/play?app=-1",
        "/games/computers/tower/play?app=calc",
        "/games/computers/a/b/play?app=0",
        "/games/computers/%2e%2e%20x/play?app=0",
        "/games/computers/tower?app=0",
    ] {
        let address = format!("paapeos://localhost{page}");
        assert!(
            matches!(
                decide(&address, &server, &local, &declared),
                Destination::Shell(_)
            ),
            "{page}"
        );
    }
    // The same path elsewhere is only an address.
    assert!(matches!(
        decide(
            "https://example.org/games/computers/tower/play?app=1",
            &server,
            &local,
            &declared
        ),
        Destination::Browser(_)
    ));
}

#[test]
fn a_services_window_starts_no_program() {
    let (server, local, declared) = lab();
    let app = declared
        .find(&url("https://grafana.homelab.example/"))
        .unwrap()
        .clone();
    let click = Ask::NewWindow(Gesture::Person);
    let step = |address: &str| in_service(&app, address, click, &server, &local, &declared);
    assert_eq!(
        step("paapeos://localhost/games/computers/tower/play?app=0"),
        Step::Open(Destination::Refused)
    );
    assert!(matches!(
        step("https://paapeos.homelab.example/games/computers/tower/play?app=0"),
        Step::Open(Destination::Browser(_))
    ));
}

mod command_plan {
    use crate::stream::{arguments, LaunchError, Places, System};
    use std::path::PathBuf;

    fn places(system: System) -> Places {
        Places {
            system,
            path: vec![PathBuf::from("/usr/bin"), PathBuf::from("relative")],
            program_files: vec![PathBuf::from("/programs")],
            applications: vec![PathBuf::from("/Applications")],
            flatpak: vec![PathBuf::from("/var/lib/flatpak/exports/bin")],
        }
    }

    #[test]
    fn each_system_looks_in_its_own_places() {
        let under = |parts: &[&str]| {
            parts[1..]
                .iter()
                .fold(PathBuf::from(parts[0]), |at, part| at.join(part))
        };
        assert_eq!(
            places(System::Linux).candidates(),
            [
                under(&["/usr/bin", "moonlight"]),
                under(&[
                    "/var/lib/flatpak/exports/bin",
                    "com.moonlight_stream.Moonlight"
                ]),
            ]
        );
        assert_eq!(
            places(System::Windows).candidates(),
            [
                under(&["/usr/bin", "Moonlight.exe"]),
                under(&["/programs", "Moonlight Game Streaming", "Moonlight.exe"]),
            ]
        );
        assert_eq!(
            places(System::MacOs).candidates(),
            [
                under(&["/usr/bin", "Moonlight"]),
                under(&["/Applications", "Moonlight.app/Contents/MacOS", "Moonlight"]),
            ]
        );
    }

    #[test]
    fn every_value_is_one_argument_and_none_is_an_option() {
        let args = arguments("192.0.2.40:47989", "Steam Big Picture; rm -rf $HOME").unwrap();
        assert_eq!(
            args,
            [
                "stream",
                "192.0.2.40:47989",
                "Steam Big Picture; rm -rf $HOME"
            ]
        );
        for (host, app) in [("-x", "Desktop"), ("192.0.2.40", "--help"), ("", "Desktop")] {
            assert!(matches!(arguments(host, app), Err(LaunchError::Refused(_))));
        }
    }
}

#[test]
fn the_clients_own_links_and_the_downloads_are_never_pages_of_the_server() {
    let (server, local, declared) = lab();
    let film = "/api/v1/files/home/content?path=films%2Fa.mkv";
    for origin in [&server, &local, &url("http://paapeos.localhost/")] {
        let at = |path: &str| {
            let origin = origin.as_str().trim_end_matches('/');
            let local = if origin.contains("homelab") {
                &local
            } else {
                &url(&format!("{origin}/"))
            };
            decide(&format!("{origin}{path}"), &server, local, &declared)
        };
        assert_eq!(at(SIGN_OUT), Destination::SignOut);
        assert_eq!(at(&format!("{SIGN_OUT}?x=1#y")), Destination::SignOut);
        assert_eq!(at(CHANGE_SERVER), Destination::ChangeServer);
        let download = format!("{film}&download=1");
        assert_eq!(at(&download), Destination::Download(download.clone()));
        // Opened in place, and pages that only look like the links.
        for page in [film, "/shell", "/shell/client", "/shell/client/sign-outs"] {
            assert_eq!(at(page), Destination::Shell(page.into()), "{page}");
        }
    }
    // On another site they are that site's pages.
    let elsewhere = format!("https://example.org{SIGN_OUT}");
    assert_eq!(
        decide(&elsewhere, &server, &local, &declared),
        Destination::Browser(url(&elsewhere))
    );
}

#[test]
fn a_service_signs_nobody_out_and_downloads_nothing() {
    let (server, local, declared) = lab();
    let grafana = declared
        .find(&url("https://grafana.homelab.example/"))
        .unwrap()
        .clone();
    let click = Ask::NewWindow(Gesture::Person);
    for path in [
        SIGN_OUT,
        CHANGE_SERVER,
        "/api/v1/files/home/content?path=a&download=1",
    ] {
        let step = |origin: &Url| {
            let address = format!("{}{path}", origin.as_str().trim_end_matches('/'));
            in_service(&grafana, &address, click, &server, &local, &declared)
        };
        assert_eq!(step(&local), Step::Open(Destination::Refused), "{path}");
        assert!(
            matches!(step(&server), Step::Open(Destination::Browser(_))),
            "{path}"
        );
    }
}

/// The shell opens the site of an application at `https`, whichever way its
/// operator wrote the link, and its window is one of paapeOS all the same.
#[test]
fn an_application_declared_in_clear_opens_at_its_safe_address() {
    let server = url("https://paapeos.homelab.example/");
    let app = |name: &str, address: &str| App {
        place: None,
        name: name.into(),
        url: address.into(),
        category: "apps".into(),
        source: AppSource::Declared,
        health: Health::Up,
        sign_in: None,
        found: Default::default(),
        checked_at: None,
    };
    let apps = [
        app("Tasks", "http://tasks.homelab.example/board"),
        app("Films", "http://films.homelab.example:8096"),
        app("Itself", "http://paapeos.homelab.example"),
        app("Notes", "https://notes.homelab.example"),
    ];
    let declared = Declared::from_lists(&server, &[], &apps);
    let found = |address: &str| declared.find(&url(address)).map(|app| app.url.to_string());
    for (address, wanted) in [
        (
            "https://tasks.homelab.example/board/7",
            Some("https://tasks.homelab.example/board"),
        ),
        (
            "http://tasks.homelab.example/board/7",
            Some("http://tasks.homelab.example/board"),
        ),
        ("https://tasks.homelab.example/other", None),
        // Another port is another program, and nothing goes back to clear.
        ("https://films.homelab.example/", None),
        ("https://films.homelab.example:8096/", None),
        ("http://notes.homelab.example/", None),
        ("https://paapeos.homelab.example/", None),
    ] {
        assert_eq!(found(address).as_deref(), wanted, "{address}");
    }
}

/// A window whose first page was stopped on its way has shown nothing,
/// whatever address its engine tells of it: its page goes to the browser
/// instead of staying empty.
#[test]
fn a_window_that_was_stopped_on_its_way_has_shown_nothing() {
    let opening = url("https://tasks.homelab.example/week");
    let shown = Shown::new(&opening);
    // Some engines ask about the first address too.
    shown.goes_to("https://tasks.homelab.example/week");
    assert!(shown.nothing() && shown.first_ask());
    // It asks again: that is no longer the opening the person asked for.
    assert!(!shown.first_ask());
    // The ticket shows nothing by itself, and may still be refused.
    shown.goes_to("https://tasks.homelab.example/.paapeos/enter?ticket=x");
    assert!(shown.nothing());
    shown.goes_to("https://tasks.homelab.example/week");
    assert!(!shown.nothing());

    // One that goes on by itself is showing pages, and opens nothing.
    let open = Shown::new(&opening);
    open.goes_to("about:blank");
    assert!(open.nothing());
    open.goes_to("https://tasks.homelab.example/month");
    assert!(!open.nothing() && !open.first_ask());
}

/// A server that this device knows by another address, or a window without
/// cookies: the program cannot answer, and the browser may still go there.
#[test]
fn a_sign_in_the_program_cannot_answer_is_for_the_browser() {
    let tasks = DeclaredApp {
        name: "Tasks".into(),
        url: url("https://tasks.homelab.example"),
        logo_names: Vec::new(),
    };
    let own = "to=https%3A//tasks.homelab.example/week&try=abc";
    let week = Some("https://tasks.homelab.example/week");
    for (address, wanted) in [
        (
            format!("https://paapeos.example.org/login/continue?{own}"),
            week,
        ),
        (
            format!("https://example.org/os/login/continue?{own}&problem=cookie"),
            week,
        ),
        (format!("https://paapeos.example.org/login?{own}"), None),
        (
            format!("https://user@paapeos.example.org/login/continue?{own}"),
            None,
        ),
        (
            format!("https://paapeos.example.org/login/continue?{own}&{own}"),
            None,
        ),
        (
            "https://paapeos.example.org/login/continue?to=https%3A//evil.example/".to_string(),
            None,
        ),
        (
            "https://paapeos.example.org/login/continue?to=javascript%3Aalert(1)".to_string(),
            None,
        ),
    ] {
        let page = sign_in_elsewhere(&tasks, &address);
        assert_eq!(page.as_deref(), wanted, "{address}");
    }
}

/// An application that sends its window to sign in is answered for itself
/// alone, and only from the page of the person's own server.
#[test]
fn a_window_asks_to_be_let_in_only_at_its_own_application() {
    let server = url("https://paapeos.homelab.example/");
    let below = url("https://homelab.example/os/");
    let tasks = DeclaredApp {
        name: "Tasks".into(),
        url: url("https://tasks.homelab.example"),
        logo_names: Vec::new(),
    };
    let own = "to=https%3A//tasks.homelab.example/week%3Fday%3D2&try=abc";
    let page = "https://paapeos.homelab.example/login/continue";
    let asked = sign_in_asked(&tasks, &format!("{page}?{own}"), &server).unwrap();
    assert_eq!(asked.to, "https://tasks.homelab.example/week?day=2");
    assert_eq!(asked.attempt, "abc");
    let under = format!("https://homelab.example/os/login/continue?{own}");
    assert!(sign_in_asked(&tasks, &under, &below).is_some());
    for address in [
        // Another page of the server, or a page like it somewhere else.
        format!("https://paapeos.homelab.example/login?{own}"),
        format!("https://paapeos.homelab.example/login/continued?{own}"),
        format!("https://evil.example/login/continue?{own}"),
        format!("http://paapeos.homelab.example/login/continue?{own}"),
        // For another application, or for none.
        format!("{page}?to=https%3A//notes.homelab.example/&try=abc"),
        format!("{page}?to=https%3A//tasks.homelab.example%40evil.example/&try=abc"),
        format!("{page}?to=http%3A//tasks.homelab.example/&try=abc"),
        format!("{page}?{own}&to=https%3A//notes.homelab.example/"),
        format!("{page}?try=abc"),
        // Without the try nothing would be tied to the window, and one that
        // keeps no cookie would go round for ever.
        format!("{page}?to=https%3A//tasks.homelab.example/"),
        format!("{page}?{own}&problem=cookie"),
        "not a url".to_string(),
    ] {
        assert_eq!(sign_in_asked(&tasks, &address, &server), None, "{address}");
    }
    // Asked for or not, the window itself shows none of these pages.
    for ask in [
        Ask::Navigation(Gesture::Page),
        Ask::Navigation(Gesture::Person),
    ] {
        let local = url("paapeos://localhost/");
        let nothing = Declared::default();
        let step = in_service(
            &tasks,
            &format!("{page}?{own}"),
            ask,
            &server,
            &local,
            &nothing,
        );
        assert_eq!(step, Step::Cancel);
    }
}
