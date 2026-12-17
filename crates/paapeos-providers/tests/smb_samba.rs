//! The `smb` adapter against a real Samba (ADR 36): the contract every
//! source passes, and what the adapter insists on.
//!
//! It runs only when `PAAPEOS_SMB_TEST_DIR` names an empty folder that a
//! Samba serves as the share of `PAAPEOS_SMB_TEST_URL`, signing in as
//! `PAAPEOS_SMB_TEST_USER` with the password in `PAAPEOS_SMB_TEST_PASSWORD_FILE`.
//! The Linux CI starts Samba in a container with made-up credentials (the
//! `samba` job of `.github/workflows/ci.yml`); without it, this test says it
//! was skipped and passes, and the SMB adapter is not known to work.

use paapeos_core::files::{FileLibrary, RelPath};
use paapeos_core::ports::ProviderError;
use paapeos_providers::files_contract;
use paapeos_providers::smb::{Encryption, Smb, SmbSettings};
use std::path::PathBuf;
use std::time::Duration;

struct Server {
    dir: PathBuf,
    url: String,
    user: String,
    password_file: PathBuf,
}

fn server() -> Option<Server> {
    let var = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
    // The CI job that starts Samba sets this: there, a missing server is a
    // failure, never a skip.
    let required = var("PAAPEOS_SMB_TEST_REQUIRED").is_some();
    let server = (|| {
        Some(Server {
            dir: PathBuf::from(var("PAAPEOS_SMB_TEST_DIR")?),
            url: var("PAAPEOS_SMB_TEST_URL")?,
            user: var("PAAPEOS_SMB_TEST_USER")?,
            password_file: PathBuf::from(var("PAAPEOS_SMB_TEST_PASSWORD_FILE")?),
        })
    })();
    assert!(
        server.is_some() || !required,
        "PAAPEOS_SMB_TEST_REQUIRED is set but the Samba to test against is not"
    );
    server
}

fn smb(server: &Server, user: &str, password_file: PathBuf, encryption: Encryption) -> Smb {
    Smb::new(
        SmbSettings::from_url(
            &server.url,
            user,
            "",
            password_file,
            encryption,
            Duration::from_secs(10),
        )
        .expect("valid settings"),
    )
}

#[tokio::test]
async fn a_real_samba_share_passes_the_contract() {
    let Some(server) = server() else {
        eprintln!("skipped: no Samba to test against (PAAPEOS_SMB_TEST_DIR is not set)");
        return;
    };
    let root = server.dir.join("root");
    if !root.join("docs").exists() {
        files_contract::write_tree(&root, &server.dir.join("outside")).expect("the tree");
    }
    let share = smb(
        &server,
        &server.user,
        server.password_file.clone(),
        Encryption::WhenOffered,
    );
    // Samba follows a link that stays inside the share on its own and
    // shows it as the file it leads to.
    files_contract::check(&share, true).await;

    // SMB 3, signed, and encrypted since the server offers it.
    let protection = share.protection().await.expect("signed in");
    assert!(protection.dialect.starts_with("SMB 3"), "{protection:?}");
    assert!(protection.signed, "{protection:?}");
    assert!(protection.encrypted, "{protection:?}");
    let strict = smb(
        &server,
        &server.user,
        server.password_file.clone(),
        Encryption::Required,
    );
    assert!(strict.item(&RelPath::root()).await.is_ok());
}

#[tokio::test]
async fn a_wrong_password_is_refused_never_taken_as_a_guest() {
    let Some(server) = server() else {
        eprintln!("skipped: no Samba to test against");
        return;
    };
    let wrong = std::env::temp_dir().join(format!("paapeos-smb-wrong-{}", std::process::id()));
    std::fs::write(&wrong, "not-the-password").expect("a file");
    // The server maps a bad password to its guest account: the adapter
    // must refuse that session, not read the share as a guest.
    for user in [server.user.as_str(), "nobody-at-all"] {
        let share = smb(&server, user, wrong.clone(), Encryption::WhenOffered);
        let error = share.item(&RelPath::root()).await.expect_err("refused");
        assert!(
            matches!(error, ProviderError::Unauthorized(_)),
            "{user}: {error:?}"
        );
        assert!(!error.to_string().contains("not-the-password"));
    }
    std::fs::remove_file(wrong).ok();
}
