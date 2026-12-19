use super::*;

fn url(text: &str) -> Url {
    Url::parse(text).unwrap()
}

#[test]
fn every_server_has_a_shell_folder_of_its_own() {
    let root = Path::new("profiles");
    let a = shell_dir(root, &url("https://a.homelab.example/"));
    assert_eq!(a, shell_dir(root, &url("https://a.homelab.example/")));
    for other in [
        "https://b.homelab.example/",
        "http://a.homelab.example/",
        "https://a.homelab.example:8443/",
        "https://a.homelab.example/paapeos/",
    ] {
        assert_ne!(a, shell_dir(root, &url(other)), "{other}");
    }
    assert_ne!(a, first_run_dir(root));
    assert_ne!(a, services_dir(root));
    assert!(a.starts_with(root.join("shell")));
    let name = a.file_name().unwrap().to_str().unwrap();
    assert_eq!(name.len(), 24);
    assert!(name.chars().all(|c| c.is_ascii_hexdigit()));
}

#[test]
fn the_folders_are_in_the_local_data_directory() {
    let own = root(local_data_dir()).unwrap();
    assert!(own.ends_with("paapeos-desktop"));
    #[cfg(windows)]
    {
        // Not the roaming profile, which follows the person to other
        // machines.
        let text = own.to_string_lossy().to_ascii_lowercase();
        assert!(text.contains("appdata\\local"), "{text}");
        assert!(!text.contains("roaming"), "{text}");
    }
    assert_eq!(root(None), None);
}

#[test]
fn a_folder_is_prepared_for_the_user_only() {
    let base = std::env::temp_dir().join(format!("paapeos-desktop-profile-{}", std::process::id()));
    let dir = base.join("shell").join("abc");
    prepare(&dir).unwrap();
    assert!(dir.is_dir());
    prepare(&dir).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for created in [&dir, &base.join("shell")] {
            let mode = std::fs::metadata(created).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o700, "{}", created.display());
        }
        // A folder that was there, open to others, is closed.
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        prepare(&dir).unwrap();
        let mode = std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
    }
    std::fs::remove_dir_all(&base).unwrap();
}
