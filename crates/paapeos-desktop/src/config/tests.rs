use super::*;
use clap::Parser;
use std::path::PathBuf;

fn options(args: &[&str]) -> Options {
    let mut all = vec!["paapeos-desktop"];
    all.extend_from_slice(args);
    Options::try_parse_from(all).unwrap()
}

fn file(text: &str) -> UserConfig {
    toml::from_str(text).unwrap()
}

#[test]
fn the_command_line_wins_over_the_file() {
    let settings = Settings::combine(
        &options(&["--url", "https://paapeos.homelab.example", "--ca-cert", "/tmp/ca.pem"]),
        file("url = \"https://other.homelab.example\"\nca_cert = \"/etc/ca.pem\"\ntimeout_seconds = 30\n"),
        PathBuf::from("/home/someone/.config/paapeos/config.toml"),
    );
    assert_eq!(
        settings.url.as_deref(),
        Some("https://paapeos.homelab.example")
    );
    assert_eq!(settings.ca_cert, Some(PathBuf::from("/tmp/ca.pem")));
    assert_eq!(settings.timeout, Duration::from_secs(30));
}

#[test]
fn the_file_of_the_command_fills_what_the_command_line_leaves_out() {
    let settings = Settings::combine(
        &options(&[]),
        file("url = \"https://paapeos.homelab.example\"\nca_cert = \"/etc/ca.pem\"\ntoken = \"paapeos_x\"\ntheme = \"tokyo-night\"\n"),
        PathBuf::from("/c/config.toml"),
    );
    assert_eq!(
        settings.url.as_deref(),
        Some("https://paapeos.homelab.example")
    );
    assert_eq!(settings.ca_cert, Some(PathBuf::from("/etc/ca.pem")));
    assert_eq!(settings.timeout, Duration::from_secs(10));
    assert_eq!(settings.window_file(), PathBuf::from("/c/desktop.toml"));
}

#[test]
fn the_commands_parse() {
    assert_eq!(options(&[]).command, None);
    assert_eq!(options(&["install"]).command, Some(Command::Install));
    assert_eq!(options(&["uninstall"]).command, Some(Command::Uninstall));
    assert_eq!(options(&["sign-out"]).command, Some(Command::SignOut));
    assert!(options(&["--fullscreen"]).fullscreen);
}

#[test]
fn an_address_typed_on_the_first_run_is_checked() {
    assert_eq!(
        typed_address("paapeos.homelab.example").unwrap(),
        "https://paapeos.homelab.example/"
    );
    assert_eq!(
        typed_address("  http://127.0.0.1:8080 ").unwrap(),
        "http://127.0.0.1:8080/"
    );
    // The credential would cross the network in clear.
    assert!(typed_address("http://192.0.2.10:8080").is_err());
    assert_eq!(
        typed_address("https://homelab.example/paapeos").unwrap(),
        "https://homelab.example/paapeos/"
    );
    for wrong in [
        "",
        "ftp://homelab.example",
        "https://user:pw@homelab.example",
        "https://",
    ] {
        assert!(typed_address(wrong).is_err(), "{wrong:?}");
    }
}

#[test]
fn remembering_the_address_keeps_the_rest_of_the_file() {
    let dir = std::env::temp_dir().join(format!("paapeos-desktop-config-{}", std::process::id()));
    let path = dir.join("config.toml");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        &path,
        "token_file = \"/run/secrets/t\"\ntheme = \"tokyo-night\"\n",
    )
    .unwrap();
    let settings = Settings::combine(
        &options(&[]),
        UserConfig::load(&path).unwrap(),
        path.clone(),
    );
    settings
        .remember_url("https://paapeos.homelab.example/")
        .unwrap();
    let again = UserConfig::load(&path).unwrap();
    assert_eq!(
        again.url.as_deref(),
        Some("https://paapeos.homelab.example/")
    );
    assert_eq!(again.theme.as_deref(), Some("tokyo-night"));
    assert_eq!(again.token_file, Some(PathBuf::from("/run/secrets/t")));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_certificate_authority_that_cannot_be_read_is_said_plainly() {
    let settings = Settings::combine(
        &options(&["--ca-cert", "/nonexistent/ca.pem"]),
        UserConfig::default(),
        PathBuf::from("/c/config.toml"),
    );
    let error = settings
        .client_config("https://paapeos.homelab.example")
        .unwrap_err();
    assert!(error.to_string().contains("/nonexistent/ca.pem"), "{error}");
    let plain = Settings::combine(
        &options(&[]),
        UserConfig::default(),
        PathBuf::from("/c/config.toml"),
    );
    let config = plain
        .client_config("https://paapeos.homelab.example")
        .unwrap();
    assert_eq!(config.base().as_str(), "https://paapeos.homelab.example/");
}

#[test]
fn plain_http_is_refused_but_on_this_machine() {
    let settings = Settings::combine(
        &options(&[]),
        UserConfig::default(),
        PathBuf::from("/c/config.toml"),
    );
    for clear in [
        "http://paapeos.homelab.example",
        "http://192.0.2.10:8080",
        "http://localhost.homelab.example",
    ] {
        let error = settings.client_config(clear).unwrap_err();
        assert!(error.to_string().contains("https://"), "{clear}: {error}");
    }
    for fine in [
        "https://paapeos.homelab.example",
        "http://127.0.0.1:8080",
        "http://localhost:8080",
        "http://[::1]:8080",
    ] {
        assert!(settings.client_config(fine).is_ok(), "{fine}");
    }
}

#[test]
fn this_machine_is_reached_directly_never_through_a_proxy() {
    for (address, loopback) in [
        ("http://127.0.0.1:8080/", true),
        ("http://127.1.2.3/", true),
        ("http://localhost/", true),
        ("http://LOCALHOST:8080/", true),
        ("http://[::1]/", true),
        ("https://paapeos.homelab.example/", false),
        ("https://192.0.2.10/", false),
        ("https://localhost.homelab.example/", false),
    ] {
        assert_eq!(
            is_loopback(&Url::parse(address).unwrap()),
            loopback,
            "{address}"
        );
    }
}

#[test]
fn the_web_views_data_goes_where_it_is_told() {
    let path = PathBuf::from("/c/config.toml");
    let told = Settings::combine(
        &options(&["--data-dir", "/tmp/desktop-test"]),
        file(""),
        path.clone(),
    );
    assert_eq!(told.profiles(), Some(PathBuf::from("/tmp/desktop-test")));
    let default = Settings::combine(&options(&[]), file(""), path);
    if let Some(dir) = default.profiles() {
        assert!(dir.ends_with("paapeos-desktop"), "{}", dir.display());
    }
}

#[test]
fn the_authority_a_person_compared_is_kept_for_the_next_opening() {
    let dir = std::env::temp_dir().join(format!("paapeos-desktop-trust-{}", std::process::id()));
    let path = dir.join("config.toml");
    let mut settings = Settings::combine(&options(&[]), UserConfig::default(), path.clone());
    let pem = "-----BEGIN CERTIFICATE-----\nAAECAwQFBgcICQoLDA0ODw==\n-----END CERTIFICATE-----\n";
    let authority = paapeos_cli::trust::store::Authority::of(pem).unwrap();
    settings
        .trust("https://paapeos.homelab.example/", &authority)
        .unwrap();
    let file = UserConfig::load(&path).unwrap();
    assert_eq!(
        file.url.as_deref(),
        Some("https://paapeos.homelab.example/")
    );
    let again = Settings::combine(&options(&[]), file, path);
    assert_eq!(again.ca_cert, settings.ca_cert);
    assert_eq!(
        std::fs::read_to_string(again.ca_cert.unwrap()).unwrap(),
        pem
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_files_language_comes_before_the_systems() {
    let file = UserConfig {
        lang: Some("es".into()),
        ..UserConfig::default()
    };
    let settings = Settings::combine(&options(&[]), file, PathBuf::from("/c/config.toml"));
    assert_eq!(settings.language(), Lang::Es);
}

#[test]
fn a_refused_address_is_told_in_the_persons_language() {
    let i18n = I18n::load().unwrap();
    let said = |typed: &str, lang| typed_address(typed).unwrap_err().text(&i18n, lang, typed);
    let wrong = said("not an address", Lang::Pt);
    assert!(wrong.contains("não é o endereço de um servidor"), "{wrong}");
    assert!(said("http://192.0.2.10:8080", Lang::Es).contains("HTTPS"));
}
