//! The machine's physical identity: one machine per identity in the pool,
//! so joining again from the same machine replaces it instead of adding a
//! twin.
//!
//! The identity is a SHA-256, never the raw id of the system, which some
//! systems ask to keep private. Where it comes from, in order:
//!
//! 1. the identity already in the state file (joining again from the same
//!    directory keeps it), or one given with `join --identity`;
//! 2. the system's own id of its installation: `/etc/machine-id` or
//!    `/var/lib/dbus/machine-id` (Linux), `/etc/hostid` (FreeBSD), the
//!    platform UUID that `ioreg` prints (macOS), the `MachineGuid` that
//!    `reg query` prints (Windows);
//! 3. failing that, as on Android, which hides such an id from apps, a
//!    value made once from the host name, the time and the process, kept in
//!    the state file from then on.
//!
//! Cloned virtual machines often share the system's id; give each one its
//! own with `join --identity`.

use std::time::Duration;
use std::time::{SystemTime, UNIX_EPOCH};

/// The identity derived from `source`: 64 hexadecimal digits, by the one
/// function the cluster runner uses too
/// ([`paapeos_core::pool::physical_identity`]).
#[must_use]
pub fn derive(source: &str) -> String {
    paapeos_core::pool::physical_identity(source)
}

/// The identity of the machine the agent runs on, from the system's id
/// of its installation, or `None` when the system does not give one.
pub async fn from_system() -> Option<String> {
    system_id().await.map(|id| derive(&id))
}

/// The identity a joining machine has: from the text `given`, else the one
/// `kept` in the state file, else the one of the `system`, else a
/// [`generated`] one.
#[must_use]
pub fn choose(given: Option<&str>, kept: Option<&str>, system: Option<String>) -> String {
    match (given, kept) {
        (Some(text), _) => derive(text),
        (None, Some(kept)) => kept.to_string(),
        (None, None) => system.unwrap_or_else(generated),
    }
}

/// An identity made from what makes this start unique, for a machine whose
/// system gives no id of its own.
#[must_use]
pub fn generated() -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let host = sysinfo::System::host_name().unwrap_or_default();
    derive(&format!(
        "generated\0{host}\0{now}\0{}\0{:p}",
        std::process::id(),
        &now
    ))
}

/// Lowercase hexadecimal digits of `bytes`.
#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
async fn system_id() -> Option<String> {
    for path in ["/etc/machine-id", "/var/lib/dbus/machine-id", "/etc/hostid"] {
        if let Ok(text) = tokio::fs::read_to_string(path).await {
            let id = text.trim();
            if !id.is_empty() {
                return Some(id.to_string());
            }
        }
    }
    None
}

#[cfg(target_os = "macos")]
async fn system_id() -> Option<String> {
    let text = tool_output(
        TOOL_LIMIT,
        "ioreg",
        &["-rd1", "-c", "IOPlatformExpertDevice"],
    )
    .await?;
    quoted_value(&text, "\"IOPlatformUUID\"")
}

#[cfg(windows)]
async fn system_id() -> Option<String> {
    let text = tool_output(
        TOOL_LIMIT,
        "reg",
        &[
            "query",
            r"HKLM\SOFTWARE\Microsoft\Cryptography",
            "/v",
            "MachineGuid",
        ],
    )
    .await?;
    text.lines()
        .find(|line| line.trim_start().starts_with("MachineGuid"))
        .and_then(|line| line.split_whitespace().last())
        .map(str::to_string)
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "freebsd",
    target_os = "macos",
    windows
)))]
async fn system_id() -> Option<String> {
    None
}

/// How long a tool that names the machine may take.
#[cfg(any(target_os = "macos", windows))]
const TOOL_LIMIT: Duration = Duration::from_secs(10);

/// What a system tool prints, run directly (no shell, nothing to answer a
/// prompt with) for at most `limit`; `None` when it fails.
pub(crate) async fn tool_output(limit: Duration, program: &str, args: &[&str]) -> Option<String> {
    let output = tokio::time::timeout(
        limit,
        tokio::process::Command::new(program)
            .args(args)
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true)
            .output(),
    )
    .await
    .ok()?
    .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The value after `key = "` on a line of `text`, up to the next quote.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn quoted_value(text: &str, key: &str) -> Option<String> {
    let line = text.lines().find(|line| line.contains(key))?;
    let after = line.split_once('=')?.1.trim();
    let value = after.trim_matches('"');
    (!value.is_empty()).then(|| value.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::pool::{Arch, Os, Registration, RunnerKind};

    #[test]
    fn an_identity_is_a_hash_the_pool_accepts() {
        let identity = derive("4c4c4544-0000-1000-8000-000000000000\n");
        assert_eq!(identity, derive("4c4c4544-0000-1000-8000-000000000000"));
        assert_eq!(identity.len(), 64);
        assert!(!identity.contains("4c4c4544"));
        let registration = Registration::new(
            "desk",
            &identity,
            Arch::Amd64,
            Os::Linux,
            4,
            1 << 30,
            vec![RunnerKind::Process],
        );
        assert!(registration.validate().is_ok());
        assert_ne!(generated(), generated());
    }

    #[test]
    fn joining_again_keeps_a_generated_identity() {
        let first = choose(None, None, None);
        assert_eq!(first.len(), 64);
        assert_eq!(choose(None, Some(&first), None), first);
        // The kept one wins over the system's; a given one over both.
        let system = || Some(derive("system"));
        assert_eq!(choose(None, None, system()), derive("system"));
        assert_eq!(choose(None, Some(&first), system()), first);
        assert_eq!(choose(Some("mine"), Some(&first), None), derive("mine"));
        assert_ne!(choose(None, None, None), first);
    }

    #[test]
    fn the_platform_uuid_is_read_from_ioreg_output() {
        let text = "+-o J314sAP  <class IOPlatformExpertDevice>\n    \
                    \"IOPlatformUUID\" = \"0A1B2C3D-0000-1111-2222-333344445555\"\n";
        assert_eq!(
            quoted_value(text, "\"IOPlatformUUID\""),
            Some("0A1B2C3D-0000-1111-2222-333344445555".into())
        );
        assert_eq!(quoted_value("nothing", "\"IOPlatformUUID\""), None);
    }

    #[tokio::test]
    async fn the_system_identity_is_stable() {
        assert_eq!(from_system().await, from_system().await);
    }
}
