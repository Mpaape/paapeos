//! The system's packages, read from the package database, and its pending
//! updates, asked of the package manager in a way that changes nothing and
//! needs no root (ADR 34): `/etc/os-release`, then the Debian-style
//! `/var/lib/dpkg/status` or the Alpine-style `/lib/apk/db/installed`.
//! Whether the system waits for a restart is `/var/run/reboot-required`.
//! A system with neither database (macOS, Windows, other distributions)
//! reports none, and the server says it is not checked.

use paapeos_core::updates::packages::{
    parse_apk_installed, parse_apk_version, parse_apt_simulation, parse_dpkg_status,
    parse_os_release, PackageReport, PendingPackage,
};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::time::Instant;

/// How long a report that nothing changed is good for.
const DAY: Duration = Duration::from_secs(24 * 60 * 60);
/// When a package manager that did not answer, busy as a rule, is asked again.
const HOUR: Duration = Duration::from_secs(60 * 60);
/// How long the package manager may take to say what is pending: it is slow
/// on a small computer.
const SIMULATION_LIMIT: Duration = Duration::from_secs(120);

/// The largest database file read.
const FILE_MAX: u64 = 64 * 1024 * 1024;

fn read(root: &Path, path: &str) -> Option<String> {
    let path = root.join(path);
    let size = std::fs::metadata(&path).ok()?.len();
    if size > FILE_MAX {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

/// What the system under `root` (`/` for this machine) has installed, or
/// `None` when no database this build reads is there. What is pending is
/// unknown in it: nobody asked the package manager.
#[must_use]
pub fn report(root: &Path, now: u64) -> Option<PackageReport> {
    let os = read(root, "etc/os-release")
        .or_else(|| read(root, "usr/lib/os-release"))
        .map(|text| parse_os_release(&text))?;
    let (format, packages) = if let Some(status) = read(root, "var/lib/dpkg/status") {
        ("dpkg", parse_dpkg_status(&status))
    } else {
        (
            "apk",
            parse_apk_installed(&read(root, "lib/apk/db/installed")?),
        )
    };
    Some(PackageReport {
        os,
        format: format.to_string(),
        packages,
        pending: Vec::new(),
        reboot_required: root.join("var/run/reboot-required").exists()
            || root.join("run/reboot-required").exists(),
        at: now,
        lists_refreshed_at: lists_refreshed_at(root, format),
        can_apply: false,
        pending_unknown: true,
        unread: None,
    })
}

fn modified(root: &Path, path: &str) -> Option<SystemTime> {
    std::fs::metadata(root.join(path)).ok()?.modified().ok()
}

/// Whether the directory `path` holds a package list, not only what the
/// package manager keeps beside them.
fn holds_lists(root: &Path, path: &str) -> bool {
    std::fs::read_dir(root.join(path)).is_ok_and(|entries| {
        entries.flatten().any(|entry| {
            let name = entry.file_name();
            name != "lock" && name != "partial" && name != "auxfiles"
        })
    })
}

/// When the package lists were last refreshed, in Unix seconds, or `0` when
/// there are none.
fn lists_refreshed_at(root: &Path, format: &str) -> u64 {
    let (lists, stamps): (&[&str], &[&str]) = if format == "dpkg" {
        (
            &["var/lib/apt/lists"],
            &["var/lib/apt/periodic/update-success-stamp"],
        )
    } else {
        (&["var/cache/apk", "etc/apk/cache"], &[])
    };
    if !lists.iter().any(|path| holds_lists(root, path)) {
        return 0;
    }
    lists
        .iter()
        .chain(stamps)
        .filter_map(|path| modified(root, path))
        .max()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_secs())
}

/// When the package database under `root` last changed.
#[must_use]
pub fn changed_at(root: &Path) -> Option<SystemTime> {
    modified(root, "var/lib/dpkg/status").or_else(|| modified(root, "lib/apk/db/installed"))
}

/// The last report, as far as the next one goes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Sent {
    /// When the database had last changed.
    changed: Option<SystemTime>,
    at: Instant,
    /// Whether the package manager said what is pending, or has no lists to
    /// say it from.
    answered: bool,
}

impl Sent {
    /// `report`, read at `at` over a database that had `changed` then.
    pub(crate) fn new(
        report: Option<&PackageReport>,
        changed: Option<SystemTime>,
        at: Instant,
    ) -> Sent {
        Sent {
            changed,
            at,
            answered: report
                .is_none_or(|report| !report.pending_unknown || report.lists_refreshed_at == 0),
        }
    }
}

/// Whether to report again at `now`: nothing was reported yet, the database
/// changed since, or a day passed; an hour, when the package manager did not
/// answer.
pub(crate) fn due(sent: Option<Sent>, changed: Option<SystemTime>, now: Instant) -> bool {
    sent.is_none_or(|sent| {
        let good_for = if sent.answered { DAY } else { HOUR };
        sent.changed != changed || now.duration_since(sent.at) >= good_for
    })
}

/// What the package manager of this machine would update; `None` when it
/// does not answer.
async fn pending(format: &str) -> Option<Vec<PendingPackage>> {
    let dpkg = format == "dpkg";
    let (program, args): (_, &[&str]) = if dpkg {
        (
            "apt-get",
            &["-s", "-o", "Debug::NoLocking=true", "dist-upgrade"],
        )
    } else {
        ("apk", &["version", "-l", "<"])
    };
    match crate::identity::tool_output(SIMULATION_LIMIT, program, args).await {
        Some(text) if dpkg => Some(parse_apt_simulation(&text)),
        Some(text) => Some(parse_apk_version(&text)),
        None => {
            tracing::warn!(program, "cannot ask which updates are pending");
            None
        }
    }
}

/// [`report`] with what is pending, which only the package manager of the
/// running system (`root` is `/`) can say.
pub(crate) async fn current(root: &Path) -> Option<PackageReport> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    let owned = root.to_path_buf();
    let mut report = tokio::task::spawn_blocking(move || report(&owned, now))
        .await
        .ok()??;
    if root == Path::new("/") {
        let pending = pending(&report.format).await;
        // Without lists it answers, and finds nothing.
        report.pending_unknown = pending.is_none() || report.lists_refreshed_at == 0;
        report.pending = pending.unwrap_or_default();
    } else {
        // A system that does not run here has nobody to ask, and what its
        // database says is all there is.
        report.pending_unknown = false;
    }
    Some(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_debian_system_is_read_and_others_report_nothing() {
        let dir = std::env::temp_dir().join(format!("paapeos-packages-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("etc")).unwrap();
        std::fs::create_dir_all(dir.join("var/lib/dpkg")).unwrap();
        std::fs::create_dir_all(dir.join("run")).unwrap();
        assert!(report(&dir, 1).is_none(), "no os-release");
        std::fs::write(dir.join("etc/os-release"), "ID=debian\nVERSION_ID=\"12\"\n").unwrap();
        assert!(report(&dir, 1).is_none(), "no database");
        std::fs::write(
            dir.join("var/lib/dpkg/status"),
            "Package: libssl3\nStatus: install ok installed\nSource: openssl\nVersion: 3.0.11-1\n",
        )
        .unwrap();
        std::fs::write(dir.join("run/reboot-required"), "").unwrap();
        let report = report(&dir, 7).unwrap();
        assert_eq!(report.format, "dpkg");
        assert_eq!(report.packages.len(), 1);
        assert!(report.reboot_required);
        assert!(report.pending_unknown, "nobody asked the package manager");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn apt_s_simulation_names_the_security_updates() {
        // Lines printed by Debian 12 and by Ubuntu 26.04.
        let debian = "\
Reading package lists...
Inst base-files [12.4+deb12u5] (12.4+deb12u15 Debian:12.15/oldstable [amd64])
Conf base-files (12.4+deb12u15 Debian:12.15/oldstable [amd64])
Inst gcc-12-base [12.2.0-14] (12.2.0-14+deb12u1 Debian:12.15/oldstable [amd64]) [libstdc++6:amd64 libgcc-s1:amd64 ]
Inst libc6 [2.36-9+deb12u7] (2.36-9+deb12u15 Debian-Security:12/oldstable-security [amd64])
Inst libgcrypt20 [1.10.1-3] (1.10.1-3+deb12u1 Debian:12.15/oldstable, Debian-Security:12/oldstable-security [amd64])
Conf libgcrypt20 (1.10.1-3+deb12u1 Debian:12.15/oldstable, Debian-Security:12/oldstable-security [amd64])
";
        let ubuntu = "\
Inst perl [5.40.1-7ubuntu0.5] (5.40.1-7ubuntu0.7 Ubuntu:26.04/resolute-updates, Ubuntu:26.04/resolute-security [amd64]) []
Inst login.defs [1:4.17.4-2ubuntu3.1] (1:4.17.4-2ubuntu3.2 Ubuntu:26.04/resolute-updates, Ubuntu:26.04/resolute-security [all])
Inst bpftool [7.7.0+7.0.0-48.48] (7.7.0+7.0.0-56.56 Ubuntu:26.04/resolute-updates [amd64])
";
        // A package that is only new, written by hand: it updates nothing.
        let new = "Inst linux-image-6.1.0-28-amd64 (6.1.119-1 Debian-Security:12/stable-security [amd64])\n";
        assert_eq!(parse_apt_simulation(new), []);
        let seen = |text| {
            parse_apt_simulation(text)
                .into_iter()
                .map(|p| (p.name, p.security))
                .collect::<Vec<_>>()
        };
        let named = |all: &[(&str, bool)]| {
            all.iter()
                .map(|(name, security)| ((*name).to_string(), *security))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            seen(debian),
            named(&[
                ("base-files", false),
                ("gcc-12-base", false),
                ("libc6", true),
                ("libgcrypt20", true)
            ])
        );
        assert_eq!(
            seen(ubuntu),
            named(&[("perl", true), ("login.defs", true), ("bpftool", false)])
        );
        let first = &parse_apt_simulation(debian)[0];
        assert_eq!(first.installed, "12.4+deb12u5");
        assert_eq!(first.candidate, "12.4+deb12u15");
    }

    #[test]
    fn apk_s_version_list_names_what_is_older() {
        // Lines printed by Alpine 3.19.
        let text = "\
Installed:                                Available:
busybox-1.36.1-r15                      < 1.36.1-r21
ca-certificates-bundle-20230506-r0      < 20261020-r0
";
        let pending = parse_apk_version(text);
        assert_eq!(pending.len(), 2);
        assert_eq!(pending[1].name, "ca-certificates-bundle");
        assert_eq!(pending[1].installed, "20230506-r0");
        assert_eq!(pending[1].candidate, "20261020-r0");
        assert!(!pending[1].security);
    }

    #[test]
    fn the_time_of_the_lists_is_known_only_where_there_are_lists() {
        let root = std::env::temp_dir().join(format!("paapeos-lists-{}", std::process::id()));
        let lists = root.join("var/lib/apt/lists");
        std::fs::create_dir_all(lists.join("partial")).unwrap();
        std::fs::create_dir_all(root.join("var/cache/apk")).unwrap();
        std::fs::write(lists.join("lock"), "").unwrap();
        assert_eq!(lists_refreshed_at(&root, "dpkg"), 0);
        assert_eq!(lists_refreshed_at(&root, "apk"), 0);
        std::fs::write(lists.join("deb.example.org_dists_stable_InRelease"), "").unwrap();
        std::fs::write(root.join("var/cache/apk/APKINDEX.0.tar.gz"), "").unwrap();
        assert!(lists_refreshed_at(&root, "dpkg") > 0);
        assert!(lists_refreshed_at(&root, "apk") > 0);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_report_is_due_at_first_on_a_change_and_once_a_day() {
        let now = Instant::now();
        let changed = Some(UNIX_EPOCH);
        let later = Some(UNIX_EPOCH + Duration::from_secs(1));
        let sent = |report: &PackageReport| Some(Sent::new(Some(report), changed, now));
        let mut report = PackageReport {
            lists_refreshed_at: 1,
            ..PackageReport::default()
        };
        assert!(due(None, changed, now));
        assert!(!due(sent(&report), changed, now + DAY / 2));
        assert!(due(sent(&report), later, now));
        assert!(due(sent(&report), changed, now + DAY));
        // The package manager was busy: it is asked again in an hour.
        report.pending_unknown = true;
        assert!(!due(sent(&report), changed, now + HOUR / 2));
        assert!(due(sent(&report), changed, now + HOUR));
        // Without lists there is nothing it could say.
        report.lists_refreshed_at = 0;
        assert!(!due(sent(&report), changed, now + DAY / 2));
        assert!(!due(
            Some(Sent::new(None, changed, now)),
            changed,
            now + DAY / 2
        ));
    }
}
