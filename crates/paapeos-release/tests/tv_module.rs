//! The television's module file: what it holds, and that it is the same file
//! every time.

use paapeos_release::tv_module::{archive, files};
use std::path::{Path, PathBuf};

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A directory as `wasm-bindgen` leaves it.
fn built(name: &str) -> PathBuf {
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).unwrap();
    for name in [
        "paapeos_tv.js",
        "paapeos_tv_bg.wasm",
        "paapeos_tv_tls.js",
        "paapeos_tv_tls_bg.wasm",
        "paapeos_tv.d.ts",
    ] {
        std::fs::write(directory.join(name), name.repeat(50)).unwrap();
    }
    directory
}

#[test]
fn it_holds_everything_a_package_is_made_from() {
    let files = files(&repository(), &built("whole")).unwrap();
    for name in [
        "LICENSE",
        "android/AndroidManifest.xml",
        "android/java/org/paapeos/tv/MainActivity.java",
        "app/archivo-OFL.txt",
        "app/config.xml",
        "app/index.html",
        "module/paapeos_tv.js",
        "module/paapeos_tv_bg.wasm",
        "module/paapeos_tv_tls.js",
        "module/paapeos_tv_tls_bg.wasm",
    ] {
        assert!(files.contains_key(name), "{name}: {:?}", files.keys());
    }
    assert!(!files.keys().any(|name| name.ends_with(".d.ts")));
    // The page is the repository's, with nobody's server in it.
    let page = String::from_utf8(files["app/index.html"].clone()).unwrap();
    assert!(page.contains(r#"<meta name="paapeos-server" content="">"#));
}

/// The width and the height a PNG says it has.
fn size(png: &[u8]) -> (u32, u32) {
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    let number = |at: usize| u32::from_be_bytes(png[at..at + 4].try_into().unwrap());
    (number(16), number(20))
}

#[test]
fn the_pictures_have_the_sizes_each_television_asks_for() {
    let files = files(&repository(), &built("pictures")).unwrap();
    for (name, expected) in [
        ("app/icon.png", (512, 423)),
        ("android/res/mipmap-xxxhdpi/icon.png", (192, 192)),
        ("android/res/drawable-xhdpi/banner.png", (320, 180)),
    ] {
        assert_eq!(size(&files[name]), expected, "{name}");
        // To look at them: PAAPEOS_TV_ART=<directory>.
        if let Ok(directory) = std::env::var("PAAPEOS_TV_ART") {
            let file = name.replace('/', "-");
            std::fs::write(Path::new(&directory).join(file), &files[name]).unwrap();
        }
    }
}

#[test]
fn the_same_files_give_the_same_bytes() {
    let built = built("twice");
    let once = archive(&files(&repository(), &built).unwrap()).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(2100));
    let twice = archive(&files(&repository(), &built).unwrap()).unwrap();
    assert!(once == twice, "a date or an order got in");
}

#[test]
fn a_module_that_was_not_built_is_named() {
    let built = built("missing");
    std::fs::remove_file(built.join("paapeos_tv_tls_bg.wasm")).unwrap();
    let why = files(&repository(), &built).unwrap_err();
    assert!(why.contains("paapeos_tv_tls_bg.wasm"), "{why}");
}
