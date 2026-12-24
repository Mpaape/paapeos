use super::*;
use std::path::PathBuf;

fn places(root: &Path) -> Places {
    Places {
        data_home: root.join("share"),
        start_menu: root.join("Start Menu").join("Programs"),
        app_data: root.join("AppData"),
        applications: root.join("Applications"),
    }
}

fn paths(plan: &Plan) -> Vec<PathBuf> {
    plan.items
        .iter()
        .map(|item| item.path().to_path_buf())
        .collect()
}

#[test]
fn linux_gets_a_desktop_entry_and_its_icon() {
    let root = Path::new("/home/someone");
    let plan = plan(
        System::Linux,
        &places(root),
        Path::new("/opt/paapeos/paapeos-desktop"),
    );
    assert_eq!(
        paths(&plan),
        vec![
            root.join("share/icons/hicolor/scalable/apps/paapeos-desktop.svg"),
            root.join("share/applications/paapeos-desktop.desktop"),
        ]
    );
    let Item::File { contents, .. } = &plan.items[1] else {
        panic!("the entry is a file");
    };
    let entry = String::from_utf8(contents.clone()).unwrap();
    assert!(entry.starts_with("[Desktop Entry]\n"), "{entry}");
    assert!(entry.contains("\nType=Application\n"), "{entry}");
    assert!(entry.contains("\nName=paapeOS\n"), "{entry}");
    assert!(
        entry.contains("\nExec=\"/opt/paapeos/paapeos-desktop\"\n"),
        "{entry}"
    );
    assert!(entry.contains("\nIcon=paapeos-desktop\n"), "{entry}");
    assert!(
        entry.contains("\nStartupWMClass=paapeos-desktop\n"),
        "{entry}"
    );
    assert_eq!(
        plan.dirs,
        Vec::<PathBuf>::new(),
        "shared directories are never removed"
    );
}

#[test]
fn an_executable_path_is_quoted_as_the_desktop_entry_standard_says() {
    assert_eq!(
        exec_line(Path::new("/opt/my apps/paapeos-desktop")),
        "\"/opt/my apps/paapeos-desktop\""
    );
    assert_eq!(
        exec_line(Path::new("/opt/a\"b/$x`y`/100%")),
        "\"/opt/a\\\\\"b/\\\\$x\\\\`y\\\\`/100%%\""
    );
}

#[test]
fn windows_gets_a_start_menu_shortcut_and_its_icon() {
    let root = Path::new("C:/Users/someone");
    let exe = Path::new("C:/Program Files/paapeOS/paapeos-desktop.exe");
    let plan = plan(System::Windows, &places(root), exe);
    assert_eq!(
        paths(&plan),
        vec![
            root.join("AppData/paapeos-desktop/paapeos.ico"),
            root.join("Start Menu/Programs/paapeOS.lnk"),
        ]
    );
    match &plan.items[1] {
        Item::Shortcut { target, icon, .. } => {
            assert_eq!(target, exe);
            assert_eq!(icon, &root.join("AppData/paapeos-desktop/paapeos.ico"));
        }
        other => panic!("expected a shortcut, got {other:?}"),
    }
    let Item::File { contents, .. } = &plan.items[0] else {
        panic!("the icon is a file");
    };
    // An icon file (type 1) with one image, a PNG.
    assert_eq!(&contents[..6], &[0, 0, 1, 0, 1, 0]);
    assert_eq!(&contents[22..26], b"\x89PNG");
    assert_eq!(contents, &windows_icon(), "the MSI's icon is the same");
    assert_eq!(plan.dirs, vec![root.join("AppData/paapeos-desktop")]);
}

#[test]
fn a_shortcut_names_the_program_by_its_plain_path() {
    // As `std::fs::canonicalize` gives it on Windows.
    let target = |exe: &str| {
        let plan = plan(System::Windows, &places(Path::new("C:")), Path::new(exe));
        match &plan.items[1] {
            Item::Shortcut { target, .. } => target.clone(),
            other => panic!("expected the shortcut, got {other:?}"),
        }
    };
    assert_eq!(
        target(r"\\?\C:\Tools\paapeos-desktop.exe"),
        PathBuf::from(r"C:\Tools\paapeos-desktop.exe")
    );
    assert_eq!(
        target(r"\\?\UNC\server\share\paapeos-desktop.exe"),
        PathBuf::from(r"\\server\share\paapeos-desktop.exe")
    );
    let other = r"\\?\Volume{0}\paapeos-desktop.exe";
    assert_eq!(target(other), PathBuf::from(other));
}

#[test]
fn macos_gets_a_bundle_whose_program_is_a_link_to_the_binary() {
    let root = Path::new("/Users/someone");
    let exe = Path::new("/usr/local/bin/paapeos-desktop");
    let plan = plan(System::MacOs, &places(root), exe);
    let bundle = root.join("Applications/paapeOS.app");
    assert_eq!(
        paths(&plan),
        vec![
            bundle.join("Contents/Info.plist"),
            bundle.join("Contents/Resources/paapeos.icns"),
            bundle.join("Contents/MacOS/paapeos-desktop"),
        ]
    );
    let Item::File { contents, .. } = &plan.items[0] else {
        panic!("the property list is a file");
    };
    let info = String::from_utf8(contents.clone()).unwrap();
    for wanted in [
        "<key>CFBundleExecutable</key>\n  <string>paapeos-desktop</string>",
        "<key>CFBundleIconFile</key>\n  <string>paapeos</string>",
        "<key>CFBundleName</key>\n  <string>paapeOS</string>",
        "<key>CFBundlePackageType</key>\n  <string>APPL</string>",
    ] {
        assert!(info.contains(wanted), "{wanted} in {info}");
    }
    assert!(matches!(&plan.items[2], Item::Link { target, .. } if target == exe));
    let Item::File { contents, .. } = &plan.items[1] else {
        panic!("the icon is a file");
    };
    assert_eq!(&contents[..4], b"icns");
    assert_eq!(
        u32::from_be_bytes(contents[4..8].try_into().unwrap()) as usize,
        contents.len()
    );
    assert_eq!(&contents[8..12], b"ic09");
    assert_eq!(
        plan.dirs,
        vec![
            bundle.join("Contents/MacOS"),
            bundle.join("Contents/Resources"),
            bundle.join("Contents"),
            bundle.clone(),
        ]
    );
}

#[test]
fn install_then_uninstall_leaves_nothing_but_what_was_there() {
    let root = std::env::temp_dir().join(format!("paapeos-desktop-install-{}", std::process::id()));
    let places = places(&root);
    // Something of someone else's in the same directory stays.
    let others = places.data_home.join("applications/other.desktop");
    std::fs::create_dir_all(others.parent().unwrap()).unwrap();
    std::fs::write(&others, "[Desktop Entry]\n").unwrap();
    let plan = plan(
        System::Linux,
        &places,
        Path::new("/opt/paapeos/paapeos-desktop"),
    );
    let written = install(&plan).unwrap();
    assert_eq!(written, paths(&plan));
    for path in paths(&plan) {
        assert!(path.is_file(), "{}", path.display());
    }
    // Installing again replaces, it does not fail.
    install(&plan).unwrap();
    let removed = uninstall(&plan).unwrap();
    assert_eq!(removed.len(), 2);
    for path in paths(&plan) {
        assert!(!path.exists(), "{}", path.display());
    }
    assert!(others.is_file());
    // Nothing to remove is not an error.
    assert_eq!(uninstall(&plan).unwrap(), Vec::<PathBuf>::new());
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_failed_install_undoes_what_it_wrote() {
    let root = std::env::temp_dir().join(format!("paapeos-desktop-undo-{}", std::process::id()));
    let places = places(&root);
    let plan = plan(
        System::Linux,
        &places,
        Path::new("/opt/paapeos/paapeos-desktop"),
    );
    // The entry's directory is a file: the second item cannot be written.
    std::fs::create_dir_all(&places.data_home).unwrap();
    std::fs::write(places.data_home.join("applications"), "in the way").unwrap();
    assert!(install(&plan).is_err());
    assert!(
        !plan.items[0].path().exists(),
        "the icon written first was removed"
    );
    std::fs::remove_dir_all(&root).unwrap();
}
