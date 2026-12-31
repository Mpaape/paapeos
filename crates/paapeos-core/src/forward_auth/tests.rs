use super::*;

const APPS: &str = r#"
    [apps.wiki]
    host = "wiki.home.example.org"
    name = "Wiki"
    link = "wiki"
    skip = ["/api/", "/hooks/"]

    [apps.notes]
    host = "notes.home.example.org"
    service = "notes"
"#;

fn apps() -> ForwardAuth {
    let apps: ForwardAuth = toml::from_str(APPS).unwrap();
    apps.validate().unwrap();
    apps
}

fn page(uri: &str) -> Request<'_> {
    Request {
        method: Some("GET"),
        proto: Some("https"),
        host: Some("wiki.home.example.org"),
        uri: Some(uri),
        accept: Some("text/html,*/*"),
        fetch_mode: Some("navigate"),
        fetch_dest: Some("document"),
        web_socket: false,
    }
}

#[test]
fn a_path_that_could_mean_another_is_never_skipped() {
    let apps = apps();
    for skipped in ["/api/", "/api/pages?x=..", "/hooks/a%20b", "/%61pi/x"] {
        assert_eq!(apps.about(&page(skipped)), About::Skipped, "{skipped}");
    }
    for guarded in [
        "/api",
        "/API/x",
        "/apis/",
        "/",
        "/api/../admin",
        "/api/%2e%2e/admin",
        "/api/%2E./admin",
        "/api/..;/admin",
        "/api//admin",
        "//api/x",
        "/api/%2fadmin",
        "/api%2Fx",
        "/api/%5c..",
        "/api/\\admin",
        "/api/%252e%252e/admin",
        "/api/%0d%0a",
        "/api/%00",
        "/api/%ff",
        "/api/%zz",
        "/api/#/../admin",
        "/api/x#",
        "api/x",
        "",
    ] {
        assert!(
            matches!(apps.about(&page(guarded)), About::Guarded { .. }),
            "{guarded}"
        );
    }
    // The other application skips nothing.
    let notes = Request {
        host: Some("notes.home.example.org"),
        ..page("/api/x")
    };
    assert!(matches!(apps.about(&notes), About::Guarded { .. }));
}

#[test]
fn the_reserved_paths_are_never_the_applications() {
    let apps = apps();
    assert!(matches!(
        apps.about(&page("/.paapeos/enter?ticket=x")),
        About::Enter {
            query: "ticket=x",
            ..
        }
    ));
    for path in [
        "/.paapeos",
        "/.paapeos/",
        "/.paapeos/enter/",
        "/.paapeos/other",
        "/.paapeos%2Fenter",
        "/%2epaapeos/enter",
    ] {
        assert_eq!(apps.about(&page(path)), About::Reserved, "{path}");
    }
}

#[test]
fn a_host_is_exact_and_an_unknown_one_is_refused() {
    let apps = apps();
    let at = |host| apps.about(&Request { host, ..page("/") });
    for known in [
        "wiki.home.example.org",
        "WIKI.home.example.org",
        "wiki.home.example.org:443",
    ] {
        assert!(matches!(at(Some(known)), About::Guarded { .. }), "{known}");
    }
    for unknown in [
        None,
        Some(""),
        Some("home.example.org"),
        Some("x.wiki.home.example.org"),
        Some("wiki.home.example.org."),
        Some("wiki.home.example.org:8443"),
        Some("wiki.home.example.org:80"),
        Some("wiki.home.example.org, notes.home.example.org"),
    ] {
        assert_eq!(at(unknown), About::UnknownHost, "{unknown:?}");
    }
}

#[test]
fn only_a_page_being_opened_is_sent_to_sign_in() {
    let apps = apps();
    let opens = |request: Request| match apps.about(&request) {
        About::Guarded { page, .. } => page,
        other => panic!("{other:?}"),
    };
    let base = page("/x");
    assert!(opens(base));
    assert!(opens(Request {
        fetch_mode: None,
        fetch_dest: None,
        ..base
    }));
    for not in [
        Request {
            method: Some("POST"),
            ..base
        },
        Request {
            method: Some("HEAD"),
            ..base
        },
        Request {
            method: None,
            ..base
        },
        Request {
            web_socket: true,
            ..base
        },
        Request {
            fetch_dest: Some("iframe"),
            ..base
        },
        Request {
            fetch_dest: None,
            ..base
        },
        Request {
            fetch_mode: Some("cors"),
            fetch_dest: Some("empty"),
            ..base
        },
        Request {
            fetch_mode: None,
            accept: Some("*/*"),
            ..base
        },
        Request {
            fetch_mode: None,
            accept: None,
            ..base
        },
    ] {
        assert!(!opens(not), "{not:?}");
    }
}

#[test]
fn what_came_by_http_is_sent_on_only_when_it_surely_did() {
    let apps = apps();
    let back = |request: Request| match apps.about(&request) {
        About::Insecure { back, .. } => back.map(str::to_string),
        other => panic!("{other:?}"),
    };
    let http = Request {
        proto: Some("http"),
        ..page("/page?x=1")
    };
    assert_eq!(back(http).as_deref(), Some("/page?x=1"));
    assert_eq!(
        back(Request {
            method: Some("POST"),
            ..http
        }),
        None
    );
    assert_eq!(
        back(Request {
            proto: None,
            ..http
        }),
        None
    );
    assert_eq!(
        back(Request {
            proto: Some("ws"),
            ..http
        }),
        None
    );
    // Not even what the application answers for by itself.
    assert_eq!(
        back(Request {
            uri: Some("/api/x"),
            method: Some("POST"),
            ..http
        }),
        None
    );
}

#[test]
fn a_way_back_stays_on_the_host() {
    for (uri, back) in [
        ("/page?x=1&y=//z", "/page?x=1&y=//z"),
        ("//evil.example", "/"),
        ("/\\evil.example", "/"),
        ("/a\r\nSet-Cookie: x=1", "/"),
        ("/a b", "/"),
        ("https://evil.example/", "/"),
        ("/.paapeos/enter?ticket=x", "/"),
        ("/%2epaapeos/enter", "/"),
        ("", "/"),
    ] {
        assert_eq!(way_back(uri), back, "{uri}");
    }
    assert_eq!(way_back(&format!("/{}", "a".repeat(BACK_MAX))), "/");

    let apps = apps();
    let to = |address: &str| apps.destination(address).map(|to| to.address());
    assert_eq!(
        to("https://wiki.home.example.org//evil.example").as_deref(),
        Some("https://wiki.home.example.org/")
    );
    assert_eq!(
        to("https://wiki.home.example.org?x=1").as_deref(),
        Some("https://wiki.home.example.org/")
    );
    for unknown in [
        "http://wiki.home.example.org/",
        "https://evil.example/",
        "https://wiki.home.example.org.evil.example/",
        "https://wiki.home.example.org@evil.example/",
        "https://wiki.home.example.org:8443/",
        "https://wiki.home.example.org\\@evil.example/",
        "https://wiki.home.example.org#@evil.example/",
        "//wiki.home.example.org/",
        "javascript:alert(1)",
        "",
    ] {
        assert_eq!(to(unknown), None, "{unknown}");
    }
}

/// `[forward_auth]` in a configuration that has what it names, with
/// `changed` made to it.
fn checked(from: &str, to: &str) -> Result<(), String> {
    let raw = format!(
        "pass_hours = 12\n{APPS}\n[apps.board]\nhost = \"board.home.example.org\"\napp = \"board\"\n"
    );
    assert!(from.is_empty() || raw.contains(from), "{from}");
    let section: ForwardAuth =
        toml::from_str(&raw.replacen(from, to, 1)).map_err(|error| error.to_string())?;
    section.validate()?;
    let config = Config::from_toml(
        "[[apps]]\nname = \"Wiki\"\nurl = \"https://wiki.home.example.org\"\n\
         [[services]]\nid = \"notes\"\nadapter = \"web\"\n[access.apps.board]\n",
    )
    .unwrap();
    section.check(
        &config,
        &Server {
            open: false,
            public_url: Some("https://paapeos.home.example.org/"),
            trusts_a_proxy: true,
        },
    )
}

#[test]
fn a_mistake_is_refused_with_its_key_named() {
    assert_eq!(checked("", ""), Ok(()));
    for (from, to, named) in [
        (
            "pass_hours = 12",
            "pass_hours = 0",
            "forward_auth.pass_hours",
        ),
        (
            "pass_hours = 12",
            "pass_hours = 721",
            "forward_auth.pass_hours",
        ),
        ("pass_hours = 12", "hours = 12", "hours"),
        ("wiki.home", "Wiki.home", "forward_auth.apps.wiki.host"),
        ("wiki.home", "*.home", "forward_auth.apps.wiki.host"),
        (
            "wiki.home.example.org",
            "wiki.home.example.org:8443",
            "forward_auth.apps.wiki.host",
        ),
        ("wiki.home.example.org", "", "forward_auth.apps.wiki.host"),
        (
            "wiki.home.example.org",
            "notes.home.example.org",
            "forward_auth.apps.wiki.host",
        ),
        (
            "wiki.home.example.org",
            "paapeos.home.example.org",
            "forward_auth.apps.wiki.host",
        ),
        (
            "name = \"Wiki\"",
            "name = \"\"",
            "forward_auth.apps.wiki.name",
        ),
        ("link = \"wiki\"", "", "forward_auth.apps.wiki"),
        (
            "link = \"wiki\"",
            "link = \"wiki\"\nservice = \"notes\"",
            "forward_auth.apps.wiki",
        ),
        (
            "link = \"wiki\"",
            "link = \"wikki\"",
            "forward_auth.apps.wiki.link",
        ),
        (
            "service = \"notes\"",
            "service = \"note\"",
            "forward_auth.apps.notes.service",
        ),
        (
            "app = \"board\"",
            "app = \"bord\"",
            "forward_auth.apps.board.app",
        ),
        ("\"/api/\"", "\"/api\"", "forward_auth.apps.wiki.skip"),
        ("\"/api/\"", "\"api/\"", "forward_auth.apps.wiki.skip"),
        // Every path: the application would be open.
        ("\"/api/\"", "\"/\"", "forward_auth.apps.wiki.skip"),
        ("\"/api/\"", "\"/a/../\"", "forward_auth.apps.wiki.skip"),
        ("\"/api/\"", "\"/.paapeos/\"", "forward_auth.apps.wiki.skip"),
    ] {
        let error = checked(from, to).expect_err(to);
        assert!(error.contains(named), "{to}: {error}");
    }
}

/// The lines for the proxies carry it as it is written, so what one reader
/// would repair and another take for something else is refused.
#[test]
fn where_a_proxy_asks_is_one_plain_address() {
    let asked_at = |address: &str| {
        let section = ForwardAuth {
            asked_at: vec![address.to_string()],
            ..ForwardAuth::default()
        };
        section.validate()
    };
    for good in [
        "http://paapeos.internal.example:8080/forward-auth",
        "https://PAAPEOS.example.org/below/forward-auth",
        "http://[2001:db8::1]:8080/forward-auth",
    ] {
        assert_eq!(asked_at(good), Ok(()), "{good}");
    }
    for bad in [
        "http://paapeos.example.org/a proxy/forward-auth",
        "http://paapeos.example.org/forward-auth ",
        " http://paapeos.example.org/forward-auth",
        "http://paapeos.example.org/\tforward-auth",
        "http://paapeos.example.org\\forward-auth",
        "http:paapeos.example.org/forward-auth",
        "http:///paapeos.example.org/forward-auth",
        "http://ana@paapeos.example.org/forward-auth",
        "http://paapeos.example.org/forward-auth?x=1",
        "http://paapeos.example.org/forward-auth#x",
        "http://paapeos.example.org/",
        "ftp://paapeos.example.org/forward-auth",
    ] {
        let refused = asked_at(bad).expect_err(bad);
        assert!(refused.starts_with("forward_auth.asked_at: "), "{refused}");
    }
}

#[test]
fn it_needs_a_sign_in_an_https_address_and_a_proxy() {
    let good = Server {
        open: false,
        public_url: Some("https://paapeos.home.example.org"),
        trusts_a_proxy: true,
    };
    let check = |server| ForwardAuth::default().check(&Config::default(), &server);
    assert_eq!(check(good), Ok(()));
    for (server, named) in [
        (Server { open: true, ..good }, "auth.mode"),
        (
            Server {
                public_url: None,
                ..good
            },
            "server.public_url",
        ),
        (
            Server {
                public_url: Some("http://paapeos.home.example.org"),
                ..good
            },
            "server.public_url",
        ),
        (
            Server {
                trusts_a_proxy: false,
                ..good
            },
            "server.trusted_proxies",
        ),
    ] {
        assert!(check(server).unwrap_err().contains(named), "{named}");
    }
}
