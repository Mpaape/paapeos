use super::*;

#[test]
fn the_device_is_named_after_the_program_and_its_system() {
    let name = device_name();
    assert!(name.starts_with("paapeOS desktop"), "{name}");
    assert!(name.contains(std::env::consts::OS), "{name}");
    assert!(name.chars().count() <= 40, "{name}");
}

#[test]
fn a_credential_never_shows_in_debug_output() {
    let credential = Credential::new("paapeos_device_abc_secret");
    assert_eq!(credential.expose(), "paapeos_device_abc_secret");
    let shown = format!(
        "{credential:?} {:?}",
        Start::SignedIn {
            credential: credential.clone(),
            name: "owner/desktop".into()
        }
    );
    assert!(!shown.contains("secret"), "{shown}");
    assert!(shown.contains("owner/desktop"), "{shown}");
}

fn asked() -> Pending {
    DeviceAuthorization {
        device_code: "r1.secret".into(),
        user_code: "BCDF-GHJK".into(),
        verification_code: Some("482913".into()),
        verification_uri: "https://paapeos.homelab.example/device".into(),
        verification_uri_complete: "https://paapeos.homelab.example/device?code=BCDF-GHJK".into(),
        expires_in: 300,
        interval: 5,
        qr_svg: None,
    }
    .into()
}

#[test]
fn a_request_kept_in_a_vault_comes_back_with_the_time_it_has_left() {
    let pending = asked();
    let text = pending.stored(1_000);
    // What a phone's vault takes.
    assert!(
        !text.is_empty() && !text.contains(char::is_whitespace),
        "{text}"
    );
    let back = |now| Pending::restore(&text, now);
    let after = |expires_in| {
        Some(Pending {
            expires_in,
            ..pending.clone()
        })
    };
    assert_eq!(back(1_070), after(230));
    assert_eq!(back(1_299), after(1));
    for over in [1_300, 9_000] {
        assert_eq!(back(over), None, "{over}");
    }
    // A clock that was set back gives no more time than there was.
    assert_eq!(back(0), after(300));
    for other in ["", "paapeos_device_a_b", "{}"] {
        assert_eq!(Pending::restore(other, 0), None, "{other}");
    }
    // The secret that collects the credential is not shown.
    assert!(!format!("{pending:?}").contains("secret"));
}

#[test]
fn what_the_server_did_not_take_is_said_in_a_sentence() {
    let i18n = I18n::load().unwrap();
    let wrong = |lang| Refused::Wrong.text(&i18n, lang);
    assert_eq!(wrong(Lang::En), "Wrong name or password.");
    assert_eq!(wrong(Lang::Pt), "Nome ou senha incorretos.");
    assert_eq!(wrong(Lang::Es), "Nombre o contraseña incorrectos.");
    let many = |wait, lang| Refused::TooMany { wait }.text(&i18n, lang);
    // Whole minutes, and never none.
    for (wait, said) in [(0, "1 min"), (60, "1 min"), (61, "2 min"), (600, "10 min")] {
        assert_eq!(
            many(wait, Lang::Pt),
            format!("Muitas tentativas. Tente de novo em {said}.")
        );
    }
    assert_eq!(many(90, Lang::En), "Too many attempts. Try again in 2 min.");
    assert_eq!(
        many(90, Lang::Es),
        "Demasiados intentos. Vuelve a intentarlo en 2 min."
    );
}
