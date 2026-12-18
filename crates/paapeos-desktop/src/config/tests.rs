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
        typed_address("  http://192.0.2.10:8080 ").unwrap(),
        "http://192.0.2.10:8080/"
    );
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
