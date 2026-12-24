//! Get the applications: what the server keeps for the house's devices
//! (ADR 59), for everybody of the house. The file for the reader's own
//! device comes first; an iPhone has no package, so it reads the steps that
//! install paapeOS from its browser.

use super::{updates, Texts};
use paapeos_core::model::Module;
use paapeos_core::presentation::format;
use paapeos_core::presentation::ui::{Block, Cell, Column, Screen, Target, Tone};
use paapeos_core::updates::index::{Offer, OfferFile, Offers};
use paapeos_core::updates::view::Refusal;

/// Where an operator chooses what is kept.
const UPDATES_PATH: &str = "/updates";
/// The key of the Android client, in the project's index.
pub const ANDROID_KEY: &str = "android";
/// The project's own clients, by their keys in its index: what a device may
/// take before anybody signs in on it (ADR 86).
pub const CLIENTS: [&str; 5] = [ANDROID_KEY, "android-tv", "tv-module", "desktop", "command"];

/// The name of the file of the client `key` for `platform` in the project's
/// release `version`, for a server that does not keep it. For Windows it is
/// the installer.
#[must_use]
pub fn release_file(key: &str, platform: &str, version: &str) -> Option<String> {
    let archive = |stem: &str, linux: &str| {
        let target = match platform {
            "windows-x86_64" => "x86_64-pc-windows-msvc.zip",
            "macos-aarch64" => "aarch64-apple-darwin.tar.gz",
            "macos-x86_64" => "x86_64-apple-darwin.tar.gz",
            "linux-x86_64" => linux,
            _ => return None,
        };
        Some(format!("{stem}-{version}-{target}"))
    };
    match (key, platform) {
        (ANDROID_KEY, "android-arm64") => {
            Some(format!("paapeos-android-{version}-arm64-v8a.apk"))
        }
        (ANDROID_KEY, "android-x86_64") => Some(format!("paapeos-android-{version}-x86_64.apk")),
        ("android-tv", ANDROID_TV) => Some(format!("paapeos-android-tv-{version}.apk")),
        ("tv-module", "television") => Some(format!("paapeos-tv-module-{version}.zip")),
        ("desktop", "windows-x86_64") => Some(format!("paapeos-desktop-{version}-x86_64.msi")),
        ("desktop", _) => archive("paapeos-desktop", "x86_64-unknown-linux-gnu.tar.gz"),
        ("command", "linux-aarch64") => {
            Some(format!("paapeos-{version}-aarch64-unknown-linux-musl.tar.gz"))
        }
        ("command", _) => archive("paapeos", "x86_64-unknown-linux-musl.tar.gz"),
        _ => None,
    }
}

/// How the platforms of Android begin.
pub const ANDROID_PLATFORMS: &str = "android-";
/// The platform of a television with Android, which has no browser to follow
/// the steps of a phone in.
const ANDROID_TV: &str = "android-tv";

/// What a person reads the page on, as far as its browser says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reader {
    /// A phone or a tablet with Android.
    Android,
    /// An iPhone.
    IPhone,
    /// An iPad that says it is one.
    IPad,
    /// A Mac, or an iPad that says it is a Mac.
    Mac,
    /// A computer with Windows.
    Windows,
    /// A computer with Linux and an Intel or AMD processor.
    Linux,
    /// A computer with Linux and an ARM processor.
    LinuxArm,
}

impl Reader {
    /// The platforms of its files. A Mac's browser does not say which
    /// processor it has, so both are its own.
    fn platforms(self) -> &'static [&'static str] {
        match self {
            // Almost every phone; the list has the file of the others.
            Reader::Android => &["android-arm64"],
            Reader::IPhone | Reader::IPad => &[],
            Reader::Mac => &["macos-aarch64", "macos-x86_64"],
            Reader::Windows => &["windows-x86_64"],
            Reader::Linux => &["linux-x86_64"],
            Reader::LinuxArm => &["linux-aarch64"],
        }
    }

    /// Whether paapeOS is installed on it from its browser.
    #[must_use]
    pub fn installs_from_browser(self) -> bool {
        matches!(self, Reader::IPhone | Reader::IPad)
    }

    /// Whether it is a phone or a tablet, already in the hand.
    #[must_use]
    pub fn is_handheld(self) -> bool {
        matches!(self, Reader::Android) || self.installs_from_browser()
    }

    /// Its own files of `offer`, else the one for any device.
    fn files(self, offer: &Offer) -> Vec<&OfferFile> {
        let of = |platforms: &[&str]| -> Vec<&OfferFile> {
            platforms
                .iter()
                .filter_map(|platform| offer.files.iter().find(|file| file.platform == *platform))
                .collect()
        };
        let own = of(self.platforms());
        if own.is_empty() && !self.installs_from_browser() {
            of(&["any"])
        } else {
            own
        }
    }
}

/// What the screen is built from.
pub struct Place<'a> {
    /// What the server keeps, or why it cannot be read.
    pub offers: Result<&'a Offers, &'a Refusal>,
    /// What the reader reads it on, when its browser says.
    pub reader: Option<Reader>,
    /// Whether the server has nowhere to keep programs.
    pub no_directory: bool,
    /// Whether the visual shell is on: the applications open nothing else.
    pub shell: bool,
    /// Whether the house signs its own certificates.
    pub authority: bool,
}

/// Numbered steps: the texts `{prefix}.1`, `{prefix}.2` and `{prefix}.3`.
fn steps(tx: &Texts<'_>, title: String, note: Option<String>, prefix: &str) -> Block {
    Block::Table {
        title,
        note,
        columns: vec![Column::text(String::new()), Column::text(String::new())],
        rows: (1..=3)
            .map(|n| {
                vec![
                    Cell::text(n.to_string()),
                    Cell::text(tx.t(&format!("{prefix}.{n}"))),
                ]
            })
            .collect(),
    }
}

/// The columns of a table of [`row`]s.
fn columns(tx: &Texts<'_>) -> Vec<Column> {
    vec![
        Column::text(tx.t("programs.col.file")),
        Column::text(tx.t("programs.col.platform")),
        Column::text(tx.t("updates.programs.col.version")),
        Column::text(tx.t("programs.col.size")),
    ]
}

/// One file, with the text of its link.
fn row(tx: &Texts<'_>, offer: &Offer, file: &OfferFile, text: String) -> Vec<Cell> {
    vec![
        Cell::Link {
            text,
            url: file.url.clone(),
        },
        Cell::text(tx.known("programs.platform", &file.platform)),
        Cell::code(offer.version.to_string()),
        Cell::text(format::bytes(tx.lang, file.size)),
    ]
}

fn has(offers: &Offers, platform: &str) -> bool {
    let mut files = offers.programs.iter().flat_map(|offer| &offer.files);
    files.any(|file| file.platform == platform)
}

/// The card "For this device": its files, or the steps of an iPhone.
fn for_this_device(tx: &Texts<'_>, offers: &Offers, reader: Reader, shell: bool) -> Vec<Block> {
    let classic = (!shell).then(|| tx.t("programs.apple_classic"));
    let with_classic = |text: String| match &classic {
        Some(classic) => format!("{text} {classic}"),
        None => text,
    };
    if reader.installs_from_browser() {
        return vec![steps(
            tx,
            tx.t("programs.here"),
            Some(with_classic(tx.t("programs.apple_note"))),
            "programs.apple",
        )];
    }
    let rows: Vec<Vec<Cell>> = offers
        .programs
        .iter()
        .flat_map(|offer| {
            reader.files(offer).into_iter().map(|file| {
                let text = tx.t("programs.download").replace("{program}", &offer.name);
                row(tx, offer, file, text)
            })
        })
        .collect();
    let mut blocks = Vec::new();
    if !rows.is_empty() {
        blocks.push(Block::Table {
            title: tx.t("programs.here"),
            note: match reader {
                // Said only where there is another file to choose.
                Reader::Android if has(offers, "android-x86_64") => {
                    Some(tx.t("programs.here_android"))
                }
                Reader::Mac if rows.len() > 1 => Some(tx.t("programs.here_mac")),
                _ => None,
            },
            columns: columns(tx),
            rows,
        });
    }
    if reader == Reader::Mac {
        blocks.push(steps(
            tx,
            tx.t("programs.ipad"),
            Some(with_classic(tx.t("programs.ipad_note"))),
            "programs.apple",
        ));
    }
    blocks
}

/// Every file of every program kept.
fn every(tx: &Texts<'_>, offers: &Offers) -> Block {
    Block::Table {
        title: tx.t("programs.all"),
        note: Some(tx.t("programs.all_note")),
        columns: columns(tx),
        rows: offers
            .programs
            .iter()
            .flat_map(|offer| {
                offer.files.iter().map(|file| {
                    let text = format!("{} · {}", offer.name, file.name);
                    row(tx, offer, file, text)
                })
            })
            .collect(),
    }
}

/// Nothing is kept: what an operator does about it, and whom others ask.
fn nothing(tx: &Texts<'_>, no_directory: bool, operator: bool) -> Block {
    let title = tx.t("programs.all");
    if !operator {
        return tx.note(title, Tone::Empty, "programs.none");
    }
    if no_directory {
        return updates::no_directory(tx, title);
    }
    Block::Table {
        title,
        note: Some(tx.t("programs.none_operator")),
        columns: vec![Column::text(String::new())],
        rows: vec![vec![Cell::Link {
            text: tx.t("programs.open_updates"),
            url: UPDATES_PATH.to_string(),
        }]],
    }
}

/// The screen of the place `Target::Programs`.
#[must_use]
pub fn screen(tx: &Texts<'_>, place: &Place<'_>) -> Screen {
    let operator = tx.caller.is_some_and(|caller| caller.role.may_act());
    let from_browser = place.reader.is_some_and(Reader::installs_from_browser);
    let mut blocks = Vec::new();
    let none = Offers::default();
    let offers = place.offers.unwrap_or(&none);
    if let Some(reader) = place.reader {
        blocks.extend(for_this_device(tx, offers, reader, place.shell));
    }
    if !place.shell && !from_browser {
        blocks.push(Block::Notice {
            title: tx.t("programs.shell"),
            tone: Tone::NotConfigured,
            text: tx.t(if operator {
                "programs.shell_operator"
            } else {
                "programs.shell_others"
            }),
            detail: None,
            code: operator.then(|| "[server]\nshell = true".to_string()),
        });
    }
    if let Err(refusal) = place.offers {
        blocks.push(updates::failed_programs(tx, refusal));
    } else if offers.programs.is_empty() {
        // An iPhone needs nothing of what could be kept.
        if operator || !from_browser {
            blocks.push(nothing(tx, place.no_directory, operator));
        }
    } else if from_browser {
        // None of these files is for it.
        blocks.push(tx.note(
            tx.t("programs.all"),
            Tone::Empty,
            "programs.on_other_devices",
        ));
    } else {
        blocks.push(every(tx, offers));
        let mut files = offers.programs.iter().flat_map(|offer| &offer.files);
        let phone =
            |platform: &str| platform.starts_with(ANDROID_PLATFORMS) && platform != ANDROID_TV;
        if files.any(|file| phone(&file.platform)) {
            let title = tx.t("programs.android_title");
            blocks.push(steps(tx, title, None, "programs.android"));
        }
        if has(offers, ANDROID_TV) {
            let title = tx.t("programs.android_tv_title");
            blocks.push(steps(tx, title, None, "programs.android_tv"));
        }
    }
    blocks.push(Block::Table {
        title: tx.t("programs.certificates"),
        note: None,
        columns: vec![Column::text(String::new())],
        rows: vec![vec![Cell::Open {
            text: tx.t(if place.authority {
                "programs.trust"
            } else {
                "programs.trust_if_warned"
            }),
            target: Target::Trust,
        }]],
    });
    Screen {
        module: Module::Apps,
        title: tx.t("programs.title"),
        blocks,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::model::{Principal, Role};
    use paapeos_core::presentation::i18n::{I18n, Lang};
    use paapeos_core::updates::view::RefusalKind;

    fn offer(key: &str, platforms: &[&str]) -> Offer {
        Offer {
            key: key.into(),
            name: format!("The {key}"),
            index: "house".into(),
            version: "1.2.0".parse().unwrap(),
            page: None,
            files: platforms
                .iter()
                .map(|platform| OfferFile {
                    platform: (*platform).into(),
                    name: format!("{key}-{platform}.bin"),
                    url: format!("/api/v1/updates/programs/{key}/files/{platform}"),
                    size: 1024,
                    sha256: "0".repeat(64),
                })
                .collect(),
        }
    }

    fn kept() -> Offers {
        Offers {
            programs: vec![
                offer("android", &["android-x86_64", "android-arm64"]),
                offer(
                    "desktop",
                    &["windows-x86_64", "macos-aarch64", "linux-x86_64"],
                ),
            ],
        }
    }

    fn drawn(role: Role, place: &Place<'_>) -> Screen {
        let i18n = I18n::load().unwrap();
        let caller = Principal {
            name: "ana".into(),
            role,
        };
        screen(
            &Texts {
                i18n: &i18n,
                lang: Lang::En,
                site: "lab",
                adapters: &[],
                caller: Some(&caller),
                asker: &paapeos_core::people::NOBODY,
            },
            place,
        )
    }

    fn place(offers: &Offers, reader: Option<Reader>) -> Place<'_> {
        Place {
            offers: Ok(offers),
            reader,
            no_directory: false,
            shell: true,
            authority: true,
        }
    }

    /// The addresses of the links of the block titled `title`.
    fn links(screen: &Screen, title: &str) -> Vec<String> {
        screen
            .blocks
            .iter()
            .filter_map(|block| match block {
                Block::Table { title: t, rows, .. } if t == title => Some(rows),
                _ => None,
            })
            .flatten()
            .flatten()
            .filter_map(|cell| match cell {
                Cell::Link { url, .. } => Some(url.clone()),
                _ => None,
            })
            .collect()
    }

    fn text(screen: &Screen) -> String {
        serde_json::to_string(screen).unwrap()
    }

    #[test]
    fn each_device_finds_its_own_file_first_and_then_every_one() {
        let kept = kept();
        for (reader, own) in [
            (
                Reader::Android,
                Some("/api/v1/updates/programs/android/files/android-arm64"),
            ),
            (
                Reader::Windows,
                Some("/api/v1/updates/programs/desktop/files/windows-x86_64"),
            ),
            (
                Reader::Mac,
                Some("/api/v1/updates/programs/desktop/files/macos-aarch64"),
            ),
            (
                Reader::Linux,
                Some("/api/v1/updates/programs/desktop/files/linux-x86_64"),
            ),
            (Reader::LinuxArm, None),
        ] {
            let screen = drawn(Role::Member, &place(&kept, Some(reader)));
            let here = links(&screen, "For this device");
            assert_eq!(here, Vec::from_iter(own.map(String::from)), "{reader:?}");
            if own.is_some() {
                assert!(
                    matches!(&screen.blocks[0], Block::Table { title, .. } if title == "For this device")
                );
            }
            assert_eq!(links(&screen, "Every program").len(), 5, "{reader:?}");
            assert_eq!(
                text(&screen).contains("may say it is a Mac"),
                reader == Reader::Mac
            );
        }
        let unknown = drawn(Role::Member, &place(&kept, None));
        assert!(links(&unknown, "For this device").is_empty());
        assert_eq!(links(&unknown, "Every program").len(), 5);
        assert!(text(&unknown).contains("This house signs its own certificates"));
    }

    #[test]
    fn a_file_of_a_release_has_the_name_the_release_gives_it() {
        let file = |key, platform| release_file(key, platform, "1.2.0");
        // As the workflow that publishes them writes them.
        let release = include_str!("../../../../.github/workflows/release.yml");
        for (key, platform, name, written) in [
            (
                "android",
                "android-arm64",
                "paapeos-android-1.2.0-arm64-v8a.apk",
                "for abi in arm64-v8a x86_64; do echo \"dist/paapeos-android-$VERSION-$abi.apk\"",
            ),
            (
                "android-tv",
                "android-tv",
                "paapeos-android-tv-1.2.0.apk",
                "dist/paapeos-android-tv-$VERSION.apk",
            ),
            (
                "desktop",
                "windows-x86_64",
                "paapeos-desktop-1.2.0-x86_64.msi",
                "dist/paapeos-desktop-$VERSION-x86_64.msi",
            ),
            (
                "desktop",
                "linux-x86_64",
                "paapeos-desktop-1.2.0-x86_64-unknown-linux-gnu.tar.gz",
                "name=\"paapeos-desktop-$VERSION-$TARGET\"",
            ),
        ] {
            assert_eq!(file(key, platform).as_deref(), Some(name));
            assert!(release.contains(written), "{written}");
        }
        for (key, platform) in [
            ("android", "windows-x86_64"),
            ("desktop", "linux-aarch64"),
            ("desktop", "any"),
            ("server", "linux-x86_64"),
        ] {
            assert_eq!(file(key, platform), None, "{key} {platform}");
        }
        for key in CLIENTS {
            assert!(
                ["android-arm64", "android-tv", "television", "linux-x86_64"]
                    .iter()
                    .any(|platform| file(key, platform).is_some()),
                "{key}"
            );
        }
    }

    #[test]
    fn a_television_s_application_is_listed_with_its_own_steps() {
        let kept = Offers {
            programs: vec![
                offer("android-tv", &["android-tv"]),
                offer("tv-module", &["television"]),
            ],
        };
        for reader in [Reader::Android, Reader::Windows, Reader::Mac] {
            let screen = drawn(Role::Member, &place(&kept, Some(reader)));
            assert!(links(&screen, "For this device").is_empty(), "{reader:?}");
            assert_eq!(
                links(&screen, "Every program"),
                [
                    "/api/v1/updates/programs/android-tv/files/android-tv",
                    "/api/v1/updates/programs/tv-module/files/television"
                ]
            );
            let shown = text(&screen);
            assert!(shown.contains("On a television with Android TV"), "{shown}");
            assert!(shown.contains("Android TV") && !shown.contains("programs."));
            assert!(!shown.contains("On an Android phone"), "{shown}");
        }
    }

    #[test]
    fn an_iphone_reads_three_steps_and_no_file() {
        let kept = kept();
        for reader in [Reader::IPhone, Reader::IPad] {
            let mut place = place(&kept, Some(reader));
            let screen = drawn(Role::Member, &place);
            let Block::Table { title, rows, .. } = &screen.blocks[0] else {
                panic!("{screen:?}");
            };
            assert_eq!((title.as_str(), rows.len()), ("For this device", 3));
            let shown = text(&screen);
            assert!(shown.contains("Add to Home Screen"));
            assert!(!shown.contains("/files/"), "{shown}");
            assert!(!shown.contains("classic pages"));
            place.shell = false;
            let shown = text(&drawn(Role::Member, &place));
            assert!(shown.contains("classic pages"));
            assert!(!shown.contains("need the visual shell"), "it does not");
        }
    }

    #[test]
    fn what_is_missing_is_said_to_who_can_change_it() {
        let none = Offers::default();
        let mut place = place(&none, Some(Reader::Android));
        place.shell = false;
        let member = text(&drawn(Role::Member, &place));
        assert_eq!(member.matches("ask who runs this house").count(), 2);
        assert!(!member.contains("shell = true") && !member.contains("/updates"));
        let operator = drawn(Role::Operator, &place);
        assert_eq!(links(&operator, "Every program"), ["/updates"]);
        assert!(text(&operator).contains("set shell = true in [server]"));
        place.no_directory = true;
        assert!(text(&drawn(Role::Operator, &place)).contains("[state]"));
        let refusal = Refusal::new(RefusalKind::Unavailable, "the state store failed");
        place.offers = Err(&refusal);
        assert!(text(&drawn(Role::Member, &place)).contains("the state store failed"));
    }
}
