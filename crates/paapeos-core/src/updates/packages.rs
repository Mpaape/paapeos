//! The package databases a system or an image keeps, read without running
//! anything: `etc/os-release`, the Debian-style `var/lib/dpkg/status` and
//! the Alpine-style `lib/apk/db/installed`. These are file formats, read
//! the same way by the machine agent and by the reader of image layers. The
//! latter also lists the application libraries it finds, in the same
//! [`PackageReport`].

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The most packages one report keeps.
pub const MAX_PACKAGES: usize = 20_000;
/// The longest name or version kept, in characters.
pub const FIELD_MAX: usize = 200;

/// What `os-release` says.
#[derive(
    Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
pub struct OsRelease {
    /// `ID`, such as `debian`.
    pub id: String,
    /// `VERSION_ID`, such as `12`.
    #[serde(default)]
    pub version_id: String,
    /// `PRETTY_NAME`.
    #[serde(default)]
    pub pretty: String,
}

/// Where an application's library is published: an advisory source has its
/// own name for each.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Ecosystem {
    /// A Python distribution.
    Python,
    /// A Node package.
    Node,
    /// A Rust crate.
    Rust,
}

/// One installed package.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
pub struct Package {
    /// Its name.
    pub name: String,
    /// Its version.
    pub version: String,
    /// The source package it was built from, when it differs (what
    /// distribution advisories name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// The ecosystem of an application's library; `None` for a package of
    /// the system.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ecosystem: Option<Ecosystem>,
}

/// An update the system's package manager would install.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PendingPackage {
    /// The package.
    pub name: String,
    /// The version installed.
    pub installed: String,
    /// The version it would install.
    pub candidate: String,
    /// Whether it comes from the distribution's security updates.
    #[serde(default)]
    pub security: bool,
}

/// The packages of a system or an image.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PackageReport {
    /// The system.
    pub os: OsRelease,
    /// Which database was read: `dpkg` or `apk`.
    #[serde(default)]
    pub format: String,
    /// What is installed.
    #[serde(default)]
    pub packages: Vec<Package>,
    /// Updates waiting, when the reporter could ask the package manager.
    #[serde(default)]
    pub pending: Vec<PendingPackage>,
    /// The package manager was not asked, or could not say what waits, so
    /// an empty `pending` does not mean that nothing does.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pending_unknown: bool,
    /// Whether the system waits for a restart to finish an update.
    #[serde(default)]
    pub reboot_required: bool,
    /// When it was read.
    #[serde(default)]
    pub at: u64,
    /// When the package manager's lists were last refreshed, which `pending`
    /// is only as new as; `0` when it is not known.
    #[serde(default)]
    pub lists_refreshed_at: u64,
    /// What is installed and was not read, so that checking this report is
    /// not a full check; `None` when all the reporter reads was read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unread: Option<String>,
    /// Whether the machine's administrator lets paapeOS ask for its security
    /// updates to be installed (ADR 56).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub can_apply: bool,
}

/// What a system runs when no security update waits: what an update of its
/// packages leads to.
pub const NOTHING_WAITS: &str = "no security updates waiting";

/// How old the package lists may be before a refresh may find more, in
/// seconds.
const LISTS_FRESH: u64 = 24 * 60 * 60;

impl PackageReport {
    /// How many of the pending updates installing the security ones would
    /// take: all of them on a system of `apk`, which marks none.
    #[must_use]
    pub fn waiting(&self) -> usize {
        let all = self.format == "apk";
        self.pending.iter().filter(|p| all || p.security).count()
    }

    /// Whether the package lists were more than a day old when this was
    /// read, so that a refresh may find newer updates than it says.
    #[must_use]
    pub fn lists_are_old(&self) -> bool {
        self.at.saturating_sub(self.lists_refreshed_at) > LISTS_FRESH
    }

    /// What the system runs, as far as security updates go:
    /// [`NOTHING_WAITS`], or what an update would change.
    ///
    /// ```
    /// use paapeos_core::updates::packages::{PackageReport, NOTHING_WAITS};
    ///
    /// let mut report = PackageReport { at: 100_000, ..PackageReport::default() };
    /// assert_eq!(report.runs(), "package lists more than a day old");
    /// report.lists_refreshed_at = 90_000;
    /// assert_eq!(report.runs(), NOTHING_WAITS);
    /// report.pending_unknown = true;
    /// assert_ne!(report.runs(), NOTHING_WAITS);
    /// ```
    #[must_use]
    pub fn runs(&self) -> &'static str {
        if self.waiting() > 0 {
            "security updates waiting"
        } else if self.pending_unknown {
            "what waits is not known"
        } else if self.lists_are_old() {
            "package lists more than a day old"
        } else {
            NOTHING_WAITS
        }
    }
}

fn clean(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .take(FIELD_MAX)
        .collect::<String>()
        .trim()
        .to_string()
}

/// Reads what `apt-get -s dist-upgrade` prints: the installed packages it
/// would replace. A package comes from security updates when one of its
/// origins is a security archive (`Debian-Security`, or a suite ending in
/// `-security`, as Ubuntu's).
///
/// ```
/// use paapeos_core::updates::packages::parse_apt_simulation;
///
/// let text = "Inst libssl3 [3.0.11-1] (3.0.15-1 Debian-Security:12/stable-security [amd64])\n";
/// assert!(parse_apt_simulation(text)[0].security);
/// ```
#[must_use]
pub fn parse_apt_simulation(text: &str) -> Vec<PendingPackage> {
    apt_replacements(text)
        .into_iter()
        .map(|(_, package)| package)
        .collect()
}

/// [`parse_apt_simulation`], each package with the name `apt-get` takes: with
/// its architecture when that is not the system's.
///
/// ```
/// use paapeos_core::updates::packages::apt_replacements;
///
/// let text = "Inst zlib1g:i386 [1:1.2-1] (1:1.2-2 Debian-Security:12/stable-security [i386])\n";
/// assert_eq!(apt_replacements(text)[0].0, "zlib1g:i386");
/// ```
#[must_use]
pub fn apt_replacements(text: &str) -> Vec<(String, PendingPackage)> {
    let pending = text.lines().filter_map(|line| {
        let (name, rest) = line.strip_prefix("Inst ")?.split_once(' ')?;
        // A new package has no installed version: it updates nothing.
        let (installed, rest) = rest.strip_prefix('[')?.split_once("] (")?;
        let (candidate, rest) = rest.split_once(' ')?;
        let origins = rest.split_once(')').map_or(rest, |(origins, _)| origins);
        let origins = origins
            .split_once(" [")
            .map_or(origins, |(origins, _)| origins);
        let security = origins
            .split(", ")
            .any(|origin| origin.starts_with("Debian-Security:") || origin.ends_with("-security"));
        let package = PendingPackage {
            name: clean(name.split(':').next().unwrap_or(name)),
            installed: clean(installed),
            candidate: clean(candidate),
            security,
        };
        Some((clean(name), package))
    });
    pending.take(MAX_PACKAGES).collect()
}

/// Reads what `apk version -l '<'` prints: the installed packages with a
/// newer version. Alpine does not mark security updates, so `security` is
/// false: advisories decide.
///
/// ```
/// use paapeos_core::updates::packages::parse_apk_version;
///
/// let text = "busybox-1.36.1-r15                      < 1.36.1-r29\n";
/// assert_eq!(parse_apk_version(text)[0].name, "busybox");
/// ```
#[must_use]
pub fn parse_apk_version(text: &str) -> Vec<PendingPackage> {
    let pending = text.lines().filter_map(|line| {
        let mut words = line.split_whitespace();
        let (full, sign, candidate) = (words.next()?, words.next()?, words.next()?);
        if sign != "<" {
            return None;
        }
        // `name-version-rN`; the name may itself have hyphens.
        let (release, _) = full.rmatch_indices('-').nth(1)?;
        Some(PendingPackage {
            name: clean(&full[..release]),
            installed: clean(&full[release + 1..]),
            candidate: clean(candidate),
            security: false,
        })
    });
    pending.take(MAX_PACKAGES).collect()
}

/// Reads `os-release`.
///
/// ```
/// use paapeos_core::updates::packages::parse_os_release;
///
/// let os = parse_os_release("ID=debian\nVERSION_ID=\"12\"\nPRETTY_NAME=\"Debian GNU/Linux 12 (bookworm)\"\n");
/// assert_eq!((os.id.as_str(), os.version_id.as_str()), ("debian", "12"));
/// ```
#[must_use]
pub fn parse_os_release(text: &str) -> OsRelease {
    let mut os = OsRelease::default();
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = clean(value.trim().trim_matches(['"', '\'']));
        match key.trim() {
            "ID" => os.id = value.to_ascii_lowercase(),
            "VERSION_ID" => os.version_id = value,
            "PRETTY_NAME" => os.pretty = value,
            _ => {}
        }
    }
    os
}

/// Reads a dpkg `status` file (or one file of `status.d/`): the packages
/// whose status ends in `installed`.
///
/// ```
/// use paapeos_core::updates::packages::parse_dpkg_status;
///
/// let text = "Package: libssl3\nStatus: install ok installed\nSource: openssl\nVersion: 3.0.11-1~deb12u2\n\n\
///             Package: gone\nStatus: deinstall ok config-files\nVersion: 1\n";
/// let packages = parse_dpkg_status(text);
/// assert_eq!(packages.len(), 1);
/// assert_eq!(packages[0].source.as_deref(), Some("openssl"));
/// ```
#[must_use]
pub fn parse_dpkg_status(text: &str) -> Vec<Package> {
    let mut packages = Vec::new();
    for stanza in text.split("\n\n") {
        let (mut name, mut version, mut source, mut status) = (None, None, None, None);
        for line in stanza.lines() {
            if let Some((key, value)) = line.split_once(':') {
                match key {
                    "Package" => name = Some(clean(value)),
                    "Version" => version = Some(clean(value)),
                    // "openssl (3.0.11-1)" names the source and its version.
                    "Source" => source = value.split_whitespace().next().map(clean),
                    "Status" => status = Some(value.trim().to_string()),
                    _ => {}
                }
            }
        }
        let installed = status.as_deref().is_none_or(|s| s.ends_with(" installed"));
        if let (Some(name), Some(version), true) = (name, version, installed) {
            if !name.is_empty() && !version.is_empty() && packages.len() < MAX_PACKAGES {
                packages.push(Package {
                    source: source.filter(|s| *s != name),
                    name,
                    version,
                    ecosystem: None,
                });
            }
        }
    }
    packages.sort();
    packages
}

/// Reads an apk `installed` database.
///
/// ```
/// use paapeos_core::updates::packages::parse_apk_installed;
///
/// let text = "P:musl\nV:1.2.4-r2\no:musl\n\nP:libcrypto3\nV:3.1.4-r1\no:openssl\n";
/// let packages = parse_apk_installed(text);
/// assert_eq!(packages.len(), 2);
/// assert_eq!(packages[0].name, "libcrypto3");
/// assert_eq!(packages[0].source.as_deref(), Some("openssl"));
/// ```
#[must_use]
pub fn parse_apk_installed(text: &str) -> Vec<Package> {
    let mut packages = Vec::new();
    for stanza in text.split("\n\n") {
        let (mut name, mut version, mut origin) = (None, None, None);
        for line in stanza.lines() {
            match line.split_at_checked(2) {
                Some(("P:", value)) => name = Some(clean(value)),
                Some(("V:", value)) => version = Some(clean(value)),
                Some(("o:", value)) => origin = Some(clean(value)),
                _ => {}
            }
        }
        if let (Some(name), Some(version)) = (name, version) {
            if !name.is_empty() && !version.is_empty() && packages.len() < MAX_PACKAGES {
                packages.push(Package {
                    source: origin.filter(|o| *o != name),
                    name,
                    version,
                    ecosystem: None,
                });
            }
        }
    }
    packages.sort();
    packages
}
