//! The system's own vault, for real: the Secret Service on Linux, the
//! Credential Manager on Windows, the Keychain on macOS. Ignored by
//! default, since a build machine may have no vault unlocked; run it with
//! `cargo test -p paapeos-desktop --test system_vault -- --ignored` on a
//! desktop (on Linux, inside a session whose keyring is unlocked).

use paapeos_desktop::vault::{SystemVault, Vault};

#[test]
#[ignore = "needs the system's vault, unlocked"]
fn the_system_vault_keeps_and_forgets_a_credential() {
    let server = format!("https://vault-test-{}.homelab.example/", std::process::id());
    let vault = SystemVault;
    assert_eq!(vault.load(&server).unwrap(), None);
    vault.store(&server, "paapeos_device_test_0123").unwrap();
    assert_eq!(
        vault.load(&server).unwrap().as_deref(),
        Some("paapeos_device_test_0123")
    );
    vault.store(&server, "paapeos_device_test_4567").unwrap();
    assert_eq!(
        vault.load(&server).unwrap().as_deref(),
        Some("paapeos_device_test_4567"),
        "a new credential replaces the old one"
    );
    vault.forget(&server).unwrap();
    assert_eq!(vault.load(&server).unwrap(), None);
    vault.forget(&server).unwrap();
}
