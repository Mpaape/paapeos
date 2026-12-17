//! The system's packages, read from the package database without running
//! anything (ADR 32): `/etc/os-release`, then the Debian-style
//! `/var/lib/dpkg/status` or the Alpine-style `/lib/apk/db/installed`.
//! Whether the system waits for a restart is `/var/run/reboot-required`.
//! A system with neither database (macOS, Windows, other distributions)
//! reports none, and the server says it is not checked.

use paapeos_core::updates::packages::{
    parse_apk_installed, parse_dpkg_status, parse_os_release, PackageReport,
};
use std::path::Path;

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
    })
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
}
