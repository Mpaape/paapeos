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
/// `None` when no database this build reads is there.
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
    })
}

fn modified(root: &Path, path: &str) -> Option<SystemTime> {
    std::fs::metadata(root.join(path)).ok()?.modified().ok()
}

/// When the package lists were last refreshed, in Unix seconds, or `0`.
fn lists_refreshed_at(root: &Path, format: &str) -> u64 {
    let paths: &[&str] = if format == "dpkg" {
        &[
            "var/lib/apt/periodic/update-success-stamp",
            "var/lib/apt/lists",
        ]
    } else {
        &["var/cache/apk", "etc/apk/cache"]
    };
    paths
        .iter()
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

/// Whether to report again at `now`: nothing was reported yet, the database
/// changed since (`sent` says when it had last changed, and when that was
/// reported), or a day passed.
pub(crate) fn due(
    sent: Option<(Option<SystemTime>, Instant)>,
    changed: Option<SystemTime>,
    now: Instant,
) -> bool {
    sent.is_none_or(|(was, at)| was != changed || now.duration_since(at) >= DAY)
}

/// What the package manager of this machine would update; nothing when it
/// does not answer.
async fn pending(format: &str) -> Vec<PendingPackage> {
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
        Some(text) if dpkg => parse_apt_simulation(&text),
        Some(text) => parse_apk_version(&text),
        None => {
            tracing::warn!(program, "cannot ask which updates are pending");
            Vec::new()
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
        report.pending = pending(&report.format).await;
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
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn apt_s_simulation_names_the_security_updates() {
        // Written in the form apt prints on Debian 12 and Ubuntu 22.04.
        let debian = "\
Reading package lists...
Inst libssl3 [3.0.11-1~deb12u2] (3.0.15-1~deb12u1 Debian-Security:12/stable-security [amd64])
Inst base-files [12.4+deb12u5] (12.4+deb12u8 Debian:12.8/stable [amd64])
Inst linux-image-6.1.0-28-amd64 (6.1.119-1 Debian-Security:12/stable-security [amd64])
Inst libc6 [2.36-9] (2.36-9+deb12u9 Debian:12.8/stable, Debian-Security:12/stable-security [amd64]) [libc-bin:amd64 ]
Conf libssl3 (3.0.15-1~deb12u1 Debian-Security:12/stable-security [amd64])
";
        let ubuntu = "\
Inst openssl [3.0.2-0ubuntu1.10] (3.0.2-0ubuntu1.18 Ubuntu:22.04/jammy-updates, Ubuntu:22.04/jammy-security [amd64])
Inst tzdata [2024a-0ubuntu0.22.04] (2024a-0ubuntu0.22.04.1 Ubuntu:22.04/jammy-updates [all])
";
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
            named(&[("libssl3", true), ("base-files", false), ("libc6", true)])
        );
        assert_eq!(seen(ubuntu), named(&[("openssl", true), ("tzdata", false)]));
        let first = &parse_apt_simulation(debian)[0];
        assert_eq!(first.installed, "3.0.11-1~deb12u2");
        assert_eq!(first.candidate, "3.0.15-1~deb12u1");
    }

    #[test]
    fn apk_s_version_list_names_what_is_older() {
        // Written in the form apk prints on Alpine 3.19.
        let text = "\
Installed:                                Available:
busybox-1.36.1-r15                      < 1.36.1-r20
ca-certificates-bundle-20230506-r0      < 20240226-r0
";
        let pending = parse_apk_version(text);
        assert_eq!(pending.len(), 2);
        assert_eq!(pending[1].name, "ca-certificates-bundle");
        assert_eq!(pending[1].installed, "20230506-r0");
        assert_eq!(pending[1].candidate, "20240226-r0");
        assert!(!pending[1].security);
    }

    #[test]
    fn a_report_is_due_at_first_on_a_change_and_once_a_day() {
        let now = Instant::now();
        let changed = Some(UNIX_EPOCH);
        let later = Some(UNIX_EPOCH + Duration::from_secs(1));
        assert!(due(None, changed, now));
        assert!(!due(Some((changed, now)), changed, now + DAY / 2));
        assert!(due(Some((changed, now)), later, now));
        assert!(due(Some((changed, now)), changed, now + DAY));
    }
}
