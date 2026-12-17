use super::*;

fn settings(url: &str, user: &str) -> Result<SmbSettings, String> {
    SmbSettings::from_url(
        url,
        user,
        "",
        "/run/secrets/smb".into(),
        Encryption::WhenOffered,
        Duration::from_secs(5),
    )
}

#[test]
fn addresses_are_read_and_checked() {
    let at = settings("smb://192.0.2.10:4450/Family%20Share/a%20b/c", "ana").unwrap();
    assert_eq!(at.addr, "192.0.2.10:4450");
    assert_eq!(at.share, "Family Share");
    assert_eq!(at.base.as_str(), "a b/c");
    let v6 = settings("smb://[2001:db8::1]/s", "ana").unwrap();
    assert_eq!(v6.addr, "[2001:db8::1]:445");
    for (url, user) in [
        ("http://192.0.2.10/s", "ana"),
        ("smb://192.0.2.10", "ana"),
        ("smb://192.0.2.10/s/../etc", "ana"),
        ("smb://ana:secret@192.0.2.10/s", "ana"),
        ("smb://192.0.2.10/s", ""),
        ("smb://192.0.2.10/s", "Guest"),
        ("smb://192.0.2.10/s/%ZZ", "ana"),
    ] {
        assert!(settings(url, user).is_err(), "{url} {user}");
    }
}

#[test]
fn paths_on_the_share_stay_under_its_folder() {
    let smb = Smb::new(settings("smb://192.0.2.10/s/base", "ana").unwrap());
    assert_eq!(smb.remote(&RelPath::root()), "base");
    assert_eq!(smb.remote(&RelPath::parse("a/b").unwrap()), "base/a/b");
    let top = Smb::new(settings("smb://192.0.2.10/s", "ana").unwrap());
    assert_eq!(top.remote(&RelPath::parse("a").unwrap()), "a");
    assert!(!format!("{smb:?}").contains("secrets"));
}

#[tokio::test]
async fn a_server_that_is_not_there_did_not_answer() {
    let dir = std::env::temp_dir().join(format!("paapeos-smb-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("password"), "not-a-real-password").unwrap();
    // A port nothing listens on, on this machine.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let smb = Smb::new(
        SmbSettings::from_url(
            &format!("smb://127.0.0.1:{port}/s"),
            "ana",
            "",
            dir.join("password"),
            Encryption::WhenOffered,
            Duration::from_secs(2),
        )
        .unwrap(),
    );
    let error = smb.item(&RelPath::root()).await.unwrap_err();
    assert!(
        matches!(
            error,
            ProviderError::Unreachable(_) | ProviderError::Timeout(_)
        ),
        "{error:?}"
    );
    assert!(!error.to_string().contains("not-a-real-password"));
    std::fs::remove_dir_all(&dir).unwrap();
}
