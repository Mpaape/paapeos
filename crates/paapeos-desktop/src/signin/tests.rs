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

#[test]
fn what_went_wrong_is_said_in_the_persons_language() {
    let i18n = I18n::load().unwrap();
    let url = "https://paapeos.homelab.example/";
    let error = ClientError::Unreachable(
        "connection failed: invalid peer certificate: NotValidForName".into(),
    );
    let said = told(&i18n, Lang::Pt, url, &error);
    assert!(said.contains("é para outro nome"), "{said}");
    assert!(said.contains("NotValidForName"), "{said}");
    assert!(!said.contains("não respondeu"), "{said}");
}
