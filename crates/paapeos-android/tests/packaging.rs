//! What the package tells Android about the network, and that every client of
//! the application is configured in one place: no compiler checks either.

use std::path::{Path, PathBuf};

const MANIFEST: &str = include_str!("../../../packaging/android/src/main/AndroidManifest.xml");
const NETWORK: &str =
    include_str!("../../../packaging/android/src/main/res/xml/network_security_config.xml");
const SERVICE_ACTIVITY: &str = include_str!(
    "../../../packaging/android/src/main/kotlin/org/paapeos/android/ServiceActivity.kt"
);

/// `xml` without its comments and with one space between words.
fn plain(xml: &str) -> String {
    let mut out = String::new();
    let mut rest = xml;
    while let Some((before, comment)) = rest.split_once("<!--") {
        out.push_str(before);
        rest = comment.split_once("-->").expect("a comment ends").1;
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[test]
fn the_web_views_trust_the_system_and_what_the_person_installed() {
    let manifest = plain(MANIFEST);
    assert!(manifest.contains("android:networkSecurityConfig=\"@xml/network_security_config\""));
    // Android ignores it beside the file, so it would only mislead.
    assert!(!manifest.contains("usesCleartextTraffic"));
    // To the letter: nothing narrower, or the shell's own address, which is
    // plain HTTP on this device, stops loading; and nothing wider.
    assert_eq!(
        plain(NETWORK),
        "<?xml version=\"1.0\" encoding=\"utf-8\"?> <network-security-config> \
         <base-config cleartextTrafficPermitted=\"true\"> <trust-anchors> \
         <certificates src=\"system\" /> <certificates src=\"user\" /> \
         </trust-anchors> </base-config> </network-security-config>"
    );
}

/// What the page of an approval opens (`back_to_application` of paapeos-web):
/// it brings the client to the front and hands nothing over.
#[test]
fn the_browser_brings_the_client_back_without_handing_anything_over() {
    let manifest = plain(MANIFEST);
    let filter = manifest
        .split("<intent-filter>")
        .find(|filter| filter.contains("\"org.paapeos.android.OPEN\""))
        .expect("the filter")
        .split("</intent-filter>")
        .next()
        .unwrap();
    assert!(filter.contains("android.intent.category.BROWSABLE"));
    assert!(filter.contains("android.intent.category.DEFAULT"));
    assert!(!filter.contains("<data"));
}

/// Android makes an activity again for a change it does not list, and the web
/// view then starts over with its first page: a code that waits for approval,
/// or the shell, would be gone from the screen.
#[test]
fn a_change_of_the_screen_or_of_the_theme_does_not_start_the_client_over() {
    let manifest = plain(MANIFEST);
    let activity = manifest
        .split("<activity ")
        .find(|activity| activity.contains("\".WryActivity\""))
        .expect("the activity");
    let listed = activity
        .split("android:configChanges=\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .expect("the changes it takes itself");
    let listed: Vec<&str> = listed.split('|').collect();
    for change in [
        // A turn, a split screen, a floating window, another display.
        "orientation",
        "screenSize",
        "smallestScreenSize",
        "screenLayout",
        "density",
        // The dark theme, the size of letters, the language.
        "uiMode",
        "fontScale",
        "locale",
        "layoutDirection",
        // A keyboard that is plugged in.
        "keyboard",
        "keyboardHidden",
        "navigation",
    ] {
        assert!(listed.contains(&change), "{change}");
    }
}

/// The bar of a service's screen is a native view above the web view, in a
/// vertical layout, so the page begins under it and cannot remove it.
#[test]
fn a_services_screen_lays_its_bar_above_the_web_view() {
    let activity = SERVICE_ACTIVITY.replace("\r\n", "\n");
    for part in [
        "override fun setContentView(view: View?)",
        "view !is WebView",
        "orientation = LinearLayout.VERTICAL",
        "dp(44)",
        "LinearLayout.HORIZONTAL",
        "Button(this)",
        "contentDescription",
        "setServiceBar",
        "MATCH_PARENT,\n                0,\n                1f",
    ] {
        assert!(activity.contains(part), "{part}");
    }
    // Its two buttons close the service's screen, returning to paapeOS behind.
    assert!(activity.contains("setOnClickListener { click() }"));
    assert!(activity.contains("finish()"));
}

fn sources(directory: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, found);
        // Test servers have no authority to trust.
        } else if path.file_name().is_some_and(|name| name != "tests.rs") {
            found.push(path);
        }
    }
}

#[test]
fn every_client_is_configured_by_the_function_that_reads_the_authorities() {
    let mut found = Vec::new();
    sources(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut found,
    );
    let own: Vec<_> = found
        .iter()
        .filter(|path| {
            std::fs::read_to_string(path)
                .unwrap()
                .contains("ClientConfig::new(")
        })
        .map(|path| path.file_name().unwrap().to_owned())
        .collect();
    assert_eq!(own, ["authorities.rs"], "use authorities::config");
}
