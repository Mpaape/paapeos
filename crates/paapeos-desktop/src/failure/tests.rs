use super::*;

const URL: &str = "https://paapeos.homelab.example/";

fn i18n() -> I18n {
    I18n::load().unwrap()
}

fn status(status: u16) -> ClientError {
    ClientError::Status {
        status,
        message: "it is off".into(),
    }
}

fn of(client: Client, kind: FailureKind, status: Option<u16>) -> Failure {
    Failure {
        client,
        kind,
        status,
        place: "connecting",
        url: URL.into(),
        said: "HTTP says so".into(),
        untrusted: false,
        trouble: None,
        misfit: None,
    }
}

/// A desk with a directory of this test's own.
fn desk(files: &tempfile::TempDir, name: &str) -> (Desk, PathBuf) {
    let directory = files
        .path()
        .join(format!("paapeos-desk-{name}-{}", std::process::id()));
    (again(&directory), directory)
}

/// The next start of the application of that directory.
fn again(directory: &std::path::Path) -> Desk {
    let app = App::new(Client::Desktop, "0.14.0", "windows");
    Desk::open(app, Some(directory.to_path_buf()))
}

#[test]
fn every_kind_says_its_sentence_its_remedy_and_its_code_in_every_language() {
    let i18n = i18n();
    for client in [Client::Desktop, Client::Phone] {
        for kind in FailureKind::ALL {
            let failure = of(client, kind, Some(500));
            let letter = client.letter();
            for lang in Lang::ALL {
                let page = page(&failure, &i18n, lang);
                let say = |key: &str| {
                    let service = i18n.t(lang, "failure.a_service");
                    escape(&about(i18n.t(lang, key), service))
                };
                for part in ["title", "text"] {
                    let text = say(&format!("failure.{}.{part}", kind.slug()));
                    assert!(page.contains(&text), "{lang:?} {kind:?}: {page}");
                }
                assert!(page.contains(&format!("<code>{letter}-{}-500<", kind.letters())));
                let first = match kind.remedies()[0] {
                    Remedy::Retry | Remedy::Status => ("retry", "failure.do.retry"),
                    Remedy::SignIn => ("retry", "failure.do.sign_in"),
                    Remedy::Back => ("change_address", "desktop.problem.address"),
                };
                let first = format!("<button data-send=\"{}\">{}<", first.0, say(first.1));
                assert!(page.contains(&first), "{lang:?} {kind:?}: {page}");
                // What the machine said is there, and closed.
                assert!(page.contains("<details><summary>") && page.contains("HTTP says so"));
                assert_eq!(page.contains("keep_trying"), kind.recovers());
                assert_eq!(
                    page.contains("data-send=\"report\""),
                    !matches!(kind, FailureKind::Unreachable | FailureKind::SignIn)
                );
                assert!(!page.contains("failure.") && !page.contains("{service}"));
            }
        }
    }
}

#[test]
fn an_error_of_the_connection_becomes_the_failure_it_is() {
    let met = |error: &ClientError| Failure::met(Client::Phone, "connecting", URL, error);
    for (error, code) in [
        (ClientError::Unreachable("refused".into()), "P-NET-000"),
        (ClientError::Timeout("/x".into()), "P-SLO-000"),
        (ClientError::Unauthorized("/x".into()), "P-SIG-401"),
        (ClientError::Forbidden("/x".into()), "P-REF-403"),
        (ClientError::NotFound("/x".into()), "P-MIS-404"),
        (status(500), "P-APP-500"),
        (status(418), "P-ANS-418"),
        // From what stands in front of a server that is away.
        (status(502), "P-NET-502"),
        (
            ClientError::Decode {
                path: "/x".into(),
                message: "no".into(),
            },
            "P-ANS-000",
        ),
    ] {
        assert_eq!(met(&error).unwrap().code(), code);
    }
    assert!(met(&ClientError::Config("no CA".into())).is_none());
    let signed_out = Failure::signed_out(Client::Phone, "shell", URL);
    assert_eq!(signed_out.code(), "P-SIG-401");
    assert_eq!(signed_out.kind(), FailureKind::SignIn);
}

#[test]
fn a_certificate_nobody_vouches_for_says_what_to_do_about_it() {
    let reason = "connection failed: invalid peer certificate: UnknownIssuer";
    let error = ClientError::Unreachable(reason.into());
    let failure = Failure::met(Client::Desktop, "connecting", URL, &error).unwrap();
    for lang in Lang::ALL {
        let page = page(&failure, &i18n(), lang);
        assert!(page.contains("ca_cert") && page.contains(URL), "{page}");
        assert!(!page.contains("{url}"));
    }
}

#[test]
fn what_is_wrong_with_the_way_there_is_said_as_it_is() {
    let i18n = i18n();
    let text = |why: &str| {
        let reason = format!("connection failed: invalid peer certificate: {why}");
        let error = ClientError::Unreachable(reason);
        let failure = Failure::met(Client::Phone, "connecting", URL, &error).unwrap();
        page(&failure, &i18n, Lang::Pt)
    };
    let says = |key: &str| i18n.t(Lang::Pt, key).replace("{url}", URL);
    for (why, key) in [
        ("NotValidForName", "connect.wrong_name"),
        ("Expired", "connect.expired"),
    ] {
        assert!(text(why).contains(&says(key)), "{why}: {}", text(why));
    }
    let old = ClientError::Incompatible {
        server: "9.0.0".into(),
        reason: "the server serves clients from 9.0.0".into(),
    };
    let failure = Failure::met(Client::Phone, "sign_in", URL, &old).unwrap();
    let said = page(&failure, &i18n, Lang::Pt);
    assert!(said.contains("9.0.0") && said.contains(env!("CARGO_PKG_VERSION")));
    // Nobody answering is what the failure says already.
    let away = ClientError::Unreachable("connection refused".into());
    let failure = Failure::met(Client::Phone, "connecting", URL, &away).unwrap();
    let general = i18n.t(Lang::Pt, "failure.unreachable.text");
    assert!(page(&failure, &i18n, Lang::Pt).contains(general));
}

#[test]
fn what_the_server_said_is_text_and_never_markup() {
    let hostile = "\"><script>alert(1)</script>";
    let mut failure = of(Client::Desktop, FailureKind::Inside, Some(500));
    failure.said = hostile.into();
    failure.url = hostile.into();
    failure.untrusted = true;
    let mut report = App::new(Client::Desktop, "0.14.0", "windows").report(
        "shell",
        failure.code(),
        &Trail::default(),
    );
    report.system = hostile.into();
    let asked = |state| Sheet {
        report: report.clone(),
        kept: None,
        state,
    };
    for html in [
        page(&failure, &i18n(), Lang::En),
        sheet(&asked(Sending::Asking), &i18n(), Lang::En),
        sheet(&asked(Sending::Refused(hostile.into())), &i18n(), Lang::En),
    ] {
        assert!(!html.contains("<script>alert"), "{html}");
        assert!(html.contains("&lt;script&gt;"));
    }
}

#[test]
fn the_same_failure_met_again_leaves_the_page_as_it_is() {
    let files = tempfile::TempDir::with_prefix("paapeos-desk-").unwrap();
    let (mut desk, _) = desk(&files, "again");
    let mut away = of(Client::Desktop, FailureKind::Unreachable, None);
    assert!(desk.failed(&away));
    away.said = "another way to say it".into();
    assert!(!desk.failed(&away));
    assert!(desk.failed(&of(Client::Desktop, FailureKind::Unreachable, Some(502))));
    desk.visit("connecting");
    assert!(desk.failed(&away), "a person pressed Try again");
}

#[test]
fn a_report_shows_every_line_that_is_sent_and_nothing_private() {
    let files = tempfile::TempDir::with_prefix("paapeos-desk-").unwrap();
    let (mut desk, directory) = desk(&files, "shown");
    assert!(desk.ask().is_none(), "nothing failed");
    desk.visit("address");
    let mut failure = of(Client::Desktop, FailureKind::Inside, Some(500));
    failure.said = "token hunter2 at https://media.example.org/A Great Film".into();
    desk.failed(&failure);
    let asked = desk.ask().unwrap();
    assert!(desk.is_open());
    let shown = sheet(&asked, &i18n(), Lang::En);
    for line in [
        ">0.14.0<",
        ">windows<",
        ">connecting<",
        ">D-APP-500<",
        ">address → connecting<",
    ] {
        assert!(shown.contains(line), "{line} in {shown}");
    }
    let note = "it stopped at https://media.example.org, password swordfish";
    let (sent, doing) = desk.send(note).unwrap();
    assert_eq!(doing.state, Sending::Doing);
    assert!(desk.send("").is_none(), "it is on its way already");
    let json = serde_json::to_string(&sent).unwrap();
    for private in ["example", "hunter2", "swordfish", "Great", "HTTP"] {
        assert!(!json.contains(private), "{private} in {json}");
    }
    assert!(sent.note.unwrap().starts_with("it stopped at [removed]"));
    assert_eq!(desk.answered(Ok(())).unwrap().state, Sending::Sent);
    assert_eq!(desk.close(false), Some(failure), "back to the failure");
    assert!(!desk.is_open());
    assert!(again(&directory).offer().is_none());
}

#[test]
fn a_report_nobody_answered_is_offered_at_the_next_start_until_it_is_dismissed() {
    let files = tempfile::TempDir::with_prefix("paapeos-desk-").unwrap();
    let (mut first, directory) = desk(&files, "kept");
    first.failed(&of(Client::Desktop, FailureKind::Inside, Some(500)));
    first.ask().unwrap();
    first.send("twice").unwrap();
    let away = ClientError::Unreachable("refused".into());
    assert_eq!(first.answered(Err(away)).unwrap().state, Sending::Kept);
    first.close(false);

    let mut next = again(&directory);
    let offered = next.offer().unwrap();
    assert_eq!(offered.kept, Some(Why::Unsent));
    assert_eq!(offered.report.note.as_deref(), Some("twice"));
    assert!(sheet(&offered, &i18n(), Lang::En).contains("report_discard"));
    assert!(next.offer().is_none(), "once in each start");
    // Closed without an answer from the person: it still waits.
    let mut next = again(&directory);
    next.offer().unwrap();
    assert_eq!(next.close(true), None);
    assert!(again(&directory).offer().is_none());
}

#[test]
fn a_report_kept_in_the_place_of_another_is_not_lost_with_it() {
    let files = tempfile::TempDir::with_prefix("paapeos-desk-").unwrap();
    let (mut first, directory) = desk(&files, "two");
    first.failed(&of(Client::Desktop, FailureKind::Inside, Some(500)));
    first.ask().unwrap();
    first.send("the older").unwrap();
    let away = || Err(ClientError::Unreachable("refused".into()));
    first.answered(away()).unwrap();
    let ended = App::new(Client::Desktop, "0.14.0", "windows").report(
        "shell",
        "D-APP-000".into(),
        &Trail::default(),
    );
    let ended = serde_json::to_vec(&ended).unwrap();
    std::fs::write(directory.join("ended.json"), ended).unwrap();

    let mut next = again(&directory);
    assert_eq!(next.offer().unwrap().kept, Some(Why::Ended));
    next.send("").unwrap();
    assert_eq!(next.answered(away()).unwrap().state, Sending::Kept);
    next.close(false);
    assert!(next.offer().is_none(), "the older one is gone");
    let kept = again(&directory).offer().unwrap();
    assert_eq!(kept.report.code, "D-APP-000");
}

#[test]
fn a_report_the_server_refuses_for_good_says_why_and_does_not_wait() {
    let files = tempfile::TempDir::with_prefix("paapeos-desk-").unwrap();
    let (mut desk, directory) = desk(&files, "refused");
    desk.failed(&of(Client::Desktop, FailureKind::Inside, Some(500)));
    desk.ask().unwrap();
    desk.send("").unwrap();
    let told = desk.answered(Err(status(422))).unwrap();
    assert_eq!(told.state, Sending::Refused("it is off".into()));
    assert!(again(&directory).offer().is_none());
}

#[test]
fn every_state_of_a_report_is_translated_and_its_buttons_are_read() {
    let report = App::new(Client::Phone, "0.14.0", "Android 14").report(
        "shell",
        "P-APP-000".into(),
        &Trail::default(),
    );
    for kept in [None, Some(Why::Ended), Some(Why::Unsent)] {
        for state in [
            Sending::Asking,
            Sending::Doing,
            Sending::Sent,
            Sending::Kept,
            Sending::Refused("no".into()),
        ] {
            let one = Sheet {
                report: report.clone(),
                kept,
                state,
            };
            let pages = Lang::ALL.map(|lang| sheet(&one, &i18n(), lang));
            assert!(pages[0] != pages[1] && pages[0] != pages[2]);
            for page in pages {
                for key in ["reports.", "failure.", "desktop."] {
                    assert!(!page.contains(key), "{key} in {page}");
                }
                for kind in page.split("data-send=\"").skip(1) {
                    let kind = kind.split('"').next().unwrap();
                    let message = format!("{{\"kind\":\"{kind}\"}}");
                    assert!(crate::page::read_message(&message).is_some(), "{kind}");
                }
            }
        }
    }
    assert_eq!(
        crate::page::read_message(r#"{"kind":"report_send","note":"x"}"#),
        Some(crate::page::Message::ReportSend("x".into()))
    );
    assert_eq!(
        crate::page::read_message(r#"{"kind":"keep_trying"}"#),
        Some(crate::page::Message::KeepTrying)
    );
}
