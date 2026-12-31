use super::*;

fn i18n() -> I18n {
    I18n::load().unwrap()
}

fn sign_in(code: &str, uri: &str, qr: Option<&str>) -> Screen {
    Screen::SignIn {
        user_code: code.into(),
        verification: None,
        verification_uri: uri.into(),
        qr_svg: qr.map(Into::into),
        expires_in: 600,
        now: false,
        password: false,
    }
}

/// The page that asks `name` for a password.
fn password(name: &str, refused: Option<Refused>) -> Screen {
    Screen::Password {
        url: "https://paapeos.homelab.example/".into(),
        name: name.into(),
        refused,
        now: false,
    }
}

#[test]
fn a_name_and_a_password_are_asked_as_a_password_manager_expects() {
    for (lang, name, secret, enter, other) in [
        (
            Lang::En,
            "Name",
            "Password",
            "Sign in",
            "Sign in with another device",
        ),
        (
            Lang::Pt,
            "Nome",
            "Senha",
            "Entrar",
            "Entrar com outro dispositivo",
        ),
        (
            Lang::Es,
            "Nombre",
            "Contraseña",
            "Entrar",
            "Entrar con otro dispositivo",
        ),
    ] {
        let html = render(&password("", None), &i18n(), lang);
        for part in [
            &format!("<label for=\"name\">{name}</label>"),
            &format!("<label for=\"password\">{secret}</label>"),
            &format!(">{enter}</button></form>"),
            &format!("data-send=\"with_device\">{other}</button>"),
            "autocomplete=\"username\" autocapitalize=\"none\"",
            "enterkeyhint=\"next\"",
            "type=\"password\" required autocomplete=\"current-password\"",
            "enterkeyhint=\"go\"",
            "data-show=\"password\" aria-pressed=\"false\"",
            "https://paapeos.homelab.example/",
        ] {
            assert!(html.contains(part), "{lang:?} {part}: {html}");
        }
        assert!(!html.contains("role=\"alert\""), "{html}");
    }
}

#[test]
fn what_the_server_did_not_take_is_said_and_only_the_name_is_kept() {
    for (refused, said) in [
        (Refused::Wrong, "Nome ou senha incorretos."),
        (
            Refused::TooMany { wait: 100 },
            "Muitas tentativas. Tente de novo em 2 min.",
        ),
    ] {
        let html = render(&password("bo", Some(refused)), &i18n(), Lang::Pt);
        assert!(
            html.contains(&format!("role=\"alert\">{said}</p>")),
            "{html}"
        );
        assert!(html.contains("value=\"bo\""), "{html}");
        // The field of the password begins empty, with the cursor in it.
        assert_eq!(html.matches("value=\"").count(), 1, "{html}");
        assert!(html.contains("enterkeyhint=\"go\" autofocus>"), "{html}");
    }
}

#[test]
fn the_code_leads_back_to_the_password_only_where_there_is_one() {
    let mut screen = sign_in("BCDF-GHJK", "https://paapeos.homelab.example/device", None);
    assert!(!render(&screen, &i18n(), Lang::En).contains("data-send=\""));
    if let Screen::SignIn { password, .. } = &mut screen {
        *password = true;
    }
    let html = render(&screen, &i18n(), Lang::En);
    assert!(html.contains("data-send=\"with_password\">Back<"), "{html}");
}

#[test]
fn a_password_leaves_the_page_in_one_message_and_shows_nowhere() {
    let sent = r#"{"kind":"password","name":" bo ","password":" two words "}"#;
    let Some(Message::Password(ask)) = read_message(sent) else {
        panic!("{sent}")
    };
    // A keyboard's own space is not the person's; one in a password is.
    assert_eq!((&*ask.name, &*ask.password), ("bo", " two words "));
    let shown = format!("{:?}", Message::Password(ask));
    assert!(shown.contains("bo") && !shown.contains("two"), "{shown}");
    for (kind, message) in [
        ("with_device", Message::WithDevice),
        ("with_password", Message::WithPassword),
    ] {
        let text = format!("{{\"kind\":\"{kind}\"}}");
        assert_eq!(read_message(&text), Some(message));
    }
    for odd in [
        r#"{"kind":"password","name":"bo"}"#,
        r#"{"kind":"password","name":"bo","password":"x","remember":true}"#,
    ] {
        assert_eq!(read_message(odd), None, "{odd}");
    }
}

fn code(recovery: bool, refused: Option<CodeRefused>) -> Screen {
    Screen::Code {
        url: "https://paapeos.homelab.example/".into(),
        asks: AsksCode::new("bo", "the ticket", 1_800_000_000),
        recovery,
        refused,
    }
}

#[test]
fn a_code_is_asked_after_the_password_of_the_app_or_of_the_paper() {
    let html = render(&code(false, None), &i18n(), Lang::Pt);
    for part in [
        "<h1>Verificação em duas etapas</h1>",
        ">Código do aplicativo de autenticação</label>",
        "autocomplete=\"one-time-code\" inputmode=\"numeric\"",
        "data-send=\"with_recovery\">Usar um código de recuperação<",
        "data-send=\"with_password\">Voltar<",
    ] {
        assert!(html.contains(part), "{part}: {html}");
    }
    let html = render(&code(true, Some(CodeRefused::Wrong)), &i18n(), Lang::Pt);
    for part in [
        ">Código de recuperação</label>",
        "role=\"alert\">Código incorreto ou já usado.</p>",
        "data-send=\"with_app\">Usar o aplicativo de autenticação<",
    ] {
        assert!(html.contains(part), "{part}: {html}");
    }
    assert!(!html.contains("inputmode") && !html.contains("the ticket"));
    let shown = format!("{:?}", code(true, None));
    assert!(!shown.contains("the ticket"), "{shown}");
}

#[test]
fn a_code_leaves_the_page_in_one_message_and_shows_nowhere() {
    let sent = r#"{"kind":"code","code":"123 456"}"#;
    let Some(Message::Code(typed)) = read_message(sent) else {
        panic!("{sent}")
    };
    assert_eq!(typed.0, "123 456");
    let shown = format!("{:?}", Message::Code(typed));
    assert!(!shown.contains("123"), "{shown}");
    for (kind, message) in [
        ("with_recovery", Message::WithRecovery),
        ("with_app", Message::WithApp),
    ] {
        let text = format!("{{\"kind\":\"{kind}\"}}");
        assert_eq!(read_message(&text), Some(message));
    }
}

#[test]
fn a_server_that_began_to_ask_for_a_sign_in_says_so_with_the_code() {
    let mut screen = sign_in("BCDF-GHJK", "https://paapeos.homelab.example/device", None);
    let said = "This server now asks you to sign in.";
    assert!(!render(&screen, &i18n(), Lang::En).contains(said));
    if let Screen::SignIn { now, .. } = &mut screen {
        *now = true;
    }
    let html = render(&screen, &i18n(), Lang::En);
    assert!(html.contains(said) && html.contains("BCDF-GHJK"), "{html}");
}

#[test]
fn the_verification_code_stands_beside_the_code_when_the_server_sends_one() {
    let mut screen = sign_in("BCDF-GHJK", "https://paapeos.homelab.example/device", None);
    assert!(!render(&screen, &i18n(), Lang::En).contains("Verification code"));
    if let Screen::SignIn { verification, .. } = &mut screen {
        *verification = Some("482 913".into());
    }
    for (lang, name) in [
        (Lang::En, "Verification code"),
        (Lang::Pt, "Código de verificação"),
        (Lang::Es, "Código de verificación"),
    ] {
        let html = render(&screen, &i18n(), lang);
        assert!(html.contains(">482 913<") && html.contains(name), "{html}");
        assert!(html.contains(">BCDF-GHJK<"), "{html}");
    }
}

#[test]
fn the_code_and_the_qr_code_are_shown() {
    let html = render(
        &sign_in(
            "BCDF-GHJK",
            "https://paapeos.homelab.example/device",
            Some("<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>"),
        ),
        &i18n(),
        Lang::En,
    );
    assert!(html.contains(">BCDF-GHJK<"), "{html}");
    assert!(
        html.contains("https://paapeos.homelab.example/device"),
        "{html}"
    );
    assert!(
        html.contains("src=\"data:image/svg+xml;base64,PHN2Zy"),
        "{html}"
    );
    assert!(html.contains("10 min"), "{html}");
}

#[test]
fn what_the_server_sent_is_text_never_markup() {
    let html = render(
        &sign_in(
            "<script>x()</script>",
            "https://evil.example/\"><script>y()</script>",
            Some("<svg onload=\"z()\"><script>z()</script></svg>"),
        ),
        &i18n(),
        Lang::En,
    );
    assert!(!html.contains("x()</script>"), "{html}");
    assert!(!html.contains("<script>y()"), "{html}");
    // The QR code is an image: its markup never enters the page.
    assert!(!html.contains("onload"), "{html}");
    let typed = render(
        &password("\"><script>n()</script>", None),
        &i18n(),
        Lang::En,
    );
    assert!(!typed.contains("<script>n()"), "{typed}");
    let problem = render(
        &Screen::Problem {
            message: "<img src=x onerror=alert(1)>".into(),
        },
        &i18n(),
        Lang::Pt,
    );
    assert!(
        problem.contains("&lt;img src=x onerror=alert(1)&gt;"),
        "{problem}"
    );
}

#[test]
fn every_screen_is_translated() {
    let screens = [
        Screen::Address {
            value: "paapeos.homelab.example".into(),
            problem: Some("no host".into()),
        },
        Screen::Connecting {
            url: "https://paapeos.homelab.example/".into(),
        },
        sign_in("BCDF-GHJK", "https://paapeos.homelab.example/device", None),
        password("bo", Some(Refused::Wrong)),
        password("bo", Some(Refused::TooMany { wait: 90 })),
        password("bo", Some(Refused::Over)),
        code(false, Some(CodeRefused::Wrong)),
        code(true, Some(CodeRefused::TooMany { wait: 90 })),
        Screen::Kept { run_only: true },
        Screen::Problem {
            message: "down".into(),
        },
        Screen::Untrusted {
            url: "https://paapeos.homelab.example/".into(),
            fingerprint: "AB:CD".into(),
        },
    ];
    let screens: Vec<Screen> = screens.into_iter().chain(own_pages("a.mkv")).collect();
    for lang in Lang::ALL {
        for screen in &screens {
            let html = render(screen, &i18n(), lang);
            for key in [
                "desktop.address",
                "desktop.signin",
                "desktop.kept",
                "desktop.problem",
                "desktop.untrusted",
                "connect.",
                "desktop.connecting",
                "desktop.continue",
                "desktop.signout",
                "desktop.download",
                "android.",
                "shell.",
                "auth.",
                "client.",
                "{name}",
                "{folder}",
                "{wait}",
            ] {
                assert!(!html.contains(key), "{lang:?}: {key} in {html}");
            }
            assert!(
                html.contains(&format!("lang=\"{}\"", lang.code())),
                "{html}"
            );
        }
    }
    let pt = render(&screens[0], &i18n(), Lang::Pt);
    assert!(pt.contains("Endereço do servidor"), "{pt}");
    assert!(pt.contains("value=\"paapeos.homelab.example\""), "{pt}");
}

/// The pages about signing out and about the download of `name`.
fn own_pages(name: &str) -> Vec<Screen> {
    let mut screens: Vec<Screen> = [
        Download::Running,
        Download::Saved {
            folder: format!("Downloads {name}"),
        },
        Download::Here { unopened: false },
        Download::Here { unopened: true },
        Download::Failed {
            message: name.into(),
        },
    ]
    .into_iter()
    .map(|state| Screen::Download {
        name: name.into(),
        state,
    })
    .collect();
    screens.extend([false, true].map(|doing| Screen::SignOut { doing }));
    screens
}

#[test]
fn every_button_of_a_download_and_of_signing_out_sends_a_message() {
    let mut sent = std::collections::BTreeSet::new();
    for screen in own_pages("a.mkv") {
        let page = render(&screen, &i18n(), Lang::En);
        for kind in page.split("data-send=\"").skip(1) {
            let kind = kind.split('"').next().unwrap();
            let message = read_message(&format!("{{\"kind\":\"{kind}\"}}"));
            assert!(message.is_some(), "{kind}");
            sent.insert(kind.to_string());
        }
    }
    let sent: Vec<&str> = sent.iter().map(String::as_str).collect();
    assert_eq!(
        sent,
        [
            "back",
            "download_cancel",
            "download_open",
            "download_retry",
            "download_send",
            "sign_out"
        ]
    );
}

#[test]
fn a_files_name_is_text_never_markup() {
    for screen in own_pages("<img src=x onerror=alert(1)>") {
        let page = render(&screen, &i18n(), Lang::En);
        assert!(!page.contains("<img"), "{page}");
    }
}

#[test]
fn a_service_bar_page_has_the_way_back_and_close_above_the_page() {
    for (lang, back, close) in [
        (Lang::En, "Back to paapeOS", "Close"),
        (Lang::Es, "Volver a paapeOS", "Cerrar"),
        (Lang::Pt, "Voltar ao paapeOS", "Fechar"),
    ] {
        let page = service_bar_page(&i18n(), lang);
        for part in [
            "height:44px",
            "service_back",
            "service_close",
            &format!("aria-label=\"{back}\""),
            &format!("aria-label=\"{close}\""),
            &format!(">{back}</button>"),
            &format!(">{close}</button>"),
        ] {
            assert!(page.contains(part), "{lang:?} {part}: {page}");
        }
        // The bar is its own document, with no script of the service page.
        assert!(page.starts_with("<!doctype html>"));
        assert!(!page.contains("padding-top"));
    }
    assert_eq!(
        bar_action(r#"{"kind":"service_back"}"#),
        Some(BarAction::Back)
    );
    assert_eq!(
        bar_action(r#"{"kind":"service_close"}"#),
        Some(BarAction::Close)
    );
    for other in [
        "",
        "{}",
        r#"{"kind":"back"}"#,
        r#"{"kind":"service_close","x":1}"#,
        r#"{"kind":"address","value":"x"}"#,
    ] {
        assert_eq!(bar_action(other), None, "{other}");
    }
}

#[test]
fn a_service_window_keeps_its_bar_above_the_whole_page() {
    let layout = service_areas(1200.0, 800.0);
    assert_eq!(
        layout.bar,
        BarRect {
            x: 0.0,
            y: 0.0,
            width: 1200.0,
            height: SERVICE_BAR_HEIGHT,
        }
    );
    assert_eq!(
        layout.page,
        BarRect {
            x: 0.0,
            y: SERVICE_BAR_HEIGHT,
            width: 1200.0,
            height: 800.0 - SERVICE_BAR_HEIGHT,
        }
    );
    // A window shorter than the bar gives what is left, never a negative page.
    let tiny = service_areas(100.0, 20.0);
    assert_eq!((tiny.bar.height, tiny.page.height), (20.0, 0.0));
    assert_eq!(tiny.page.y, 20.0);
}

#[test]
fn only_the_messages_the_pages_send_are_read() {
    assert_eq!(
        read_message(r#"{"kind":"address","value":"paapeos.homelab.example"}"#),
        Some(Message::Address("paapeos.homelab.example".into()))
    );
    assert_eq!(read_message(r#"{"kind":"retry"}"#), Some(Message::Retry));
    assert_eq!(
        read_message(r#"{"kind":"change_address"}"#),
        Some(Message::ChangeAddress)
    );
    assert_eq!(
        read_message(r#"{"kind":"continue"}"#),
        Some(Message::Continue)
    );
    for odd in [
        "",
        "x",
        r#"{"kind":"run","value":"rm"}"#,
        r#"{"kind":"address"}"#,
        "[1]",
    ] {
        assert_eq!(read_message(odd), None, "{odd}");
    }
}

#[test]
fn base64_is_the_standard_one() {
    assert_eq!(base64(b""), "");
    assert_eq!(base64(b"f"), "Zg==");
    assert_eq!(base64(b"fo"), "Zm8=");
    assert_eq!(base64(b"foo"), "Zm9v");
    assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    assert_eq!(base64(&[0xfb, 0xff]), "+/8=");
}

#[test]
fn a_message_counts_only_from_the_programs_own_page_once_loaded() {
    let retry = r#"{"kind":"retry"}"#;
    assert_eq!(
        message_from("about:blank", true, retry),
        Some(Message::Retry)
    );
    // Not loaded yet: the shell's document may still be there.
    assert_eq!(message_from("about:blank", false, retry), None);
    // The shell, a server or a service never speak to the program.
    for page in [
        "paapeos://localhost/shell",
        "http://paapeos.localhost/shell",
        "https://paapeos.homelab.example/shell",
        "https://grafana.homelab.example/",
        "",
    ] {
        assert_eq!(message_from(page, true, retry), None, "{page}");
    }
    assert_eq!(message_from("about:blank", true, "nonsense"), None);
}

#[test]
fn only_the_exact_native_html_navigation_is_allowed_once() {
    let mut expected = Some(native_navigation("<p>native</p>", true));
    assert_eq!(
        expected.as_deref(),
        Some("data:text/html;charset=utf-8;base64,PHA+bmF0aXZlPC9wPg==")
    );
    assert!(!take_native_navigation(
        &mut expected,
        "data:text/html;charset=utf-8;base64,PHNjcmlwdD4="
    ));
    assert!(!take_native_navigation(&mut expected, "about:blank"));
    let address = expected.clone().unwrap();
    assert!(take_native_navigation(&mut expected, &address));
    assert!(!take_native_navigation(&mut expected, &address));
    assert_eq!(native_navigation("<p>native</p>", false), OWN_PAGE);
}
