use super::*;

const SERVER: &str = "https://paapeos.homelab.example/";

#[test]
fn a_memory_vault_keeps_forgets_and_tells_servers_apart() {
    let vault = MemoryVault::default();
    assert_eq!(vault.load(SERVER).unwrap(), None);
    vault.store(SERVER, "paapeos_device_a_b").unwrap();
    assert_eq!(
        vault.load(SERVER).unwrap().as_deref(),
        Some("paapeos_device_a_b")
    );
    assert_eq!(vault.load("https://other.homelab.example/").unwrap(), None);
    vault.forget(SERVER).unwrap();
    assert_eq!(vault.load(SERVER).unwrap(), None);
    // Forgetting what is not there is not an error.
    vault.forget(SERVER).unwrap();
}

#[test]
fn a_vault_that_is_not_there_says_so() {
    let vault = MemoryVault::unavailable();
    assert!(matches!(
        vault.load(SERVER),
        Err(VaultError::Unavailable(_))
    ));
    assert!(matches!(
        vault.store(SERVER, "x"),
        Err(VaultError::Unavailable(_))
    ));
}

#[test]
fn without_a_vault_the_credential_lasts_this_run_only() {
    let keeper = Keeper::new(Box::new(MemoryVault::unavailable()));
    assert_eq!(keeper.load(SERVER), None);
    assert_eq!(keeper.store(SERVER, "paapeos_device_a_b"), Kept::ForThisRun);
    assert_eq!(keeper.load(SERVER).as_deref(), Some("paapeos_device_a_b"));
    keeper.forget(SERVER);
    assert_eq!(keeper.load(SERVER), None);
}

#[test]
fn with_a_vault_the_credential_is_kept_there() {
    let keeper = Keeper::new(Box::new(MemoryVault::default()));
    assert_eq!(keeper.store(SERVER, "paapeos_device_a_b"), Kept::InTheVault);
    assert_eq!(keeper.load(SERVER).as_deref(), Some("paapeos_device_a_b"));
    keeper.forget(SERVER);
    assert_eq!(keeper.load(SERVER), None);
}

#[test]
fn an_empty_credential_is_never_kept() {
    let vault = MemoryVault::default();
    assert!(matches!(
        vault.store(SERVER, "  "),
        Err(VaultError::Failed(_))
    ));
}
