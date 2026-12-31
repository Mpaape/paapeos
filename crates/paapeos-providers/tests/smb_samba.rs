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
async fn a_real_samba_share_passes_the_contract_of_writing() {
    use paapeos_core::files::{FileEditor, WriteError};
    let Some(server) = server() else {
        eprintln!("skipped: no Samba to test against");
        return;
    };
    // The share `contract` is read only for the account: the storage says
    // no, and the adapter says that it was the storage.
    let locked = smb(
        &server,
        &server.user,
        server.password_file.clone(),
        Encryption::WhenOffered,
    );
    let new = RelPath::parse("new").expect("a path");
    assert_eq!(locked.make_folder(&new).await, Err(WriteError::Denied));
    assert_eq!(locked.make_file(&new).await, Err(WriteError::Denied));

    // The share `writing` follows the links of its own disk without saying
    // so, as Samba does unless told otherwise. The source is a folder of it.
    let root = server.dir.join("writing").join("home");
    std::fs::create_dir_all(&root).expect("the root");
    let open = Server {
        url: server.url.replace("/contract", "/writing/home"),
        ..server
    };
    let share = smb(
        &open,
        &open.user,
        open.password_file.clone(),
        Encryption::WhenOffered,
    );
    files_contract::check_writes(&share, &share, &root).await;

    // A folder with such a link in it is not erased, and says why; nor is
    // anything written, moved or thrown away through one.
    #[cfg(unix)]
    {
        let at = |text: &str| RelPath::parse(text).expect("a path");
        std::fs::create_dir_all(root.join("real")).expect("a folder");
        std::fs::write(root.join("real/one.txt"), "one").expect("a file");
        std::os::unix::fs::symlink("real", root.join("alias")).expect("a link");
        assert_eq!(share.erase(&at("alias")).await, Err(WriteError::Link));
        assert_eq!(
            share.erase(&at("alias/one.txt")).await,
            Err(WriteError::Link)
        );
        assert_eq!(
            share.rename(&at("alias/one.txt"), &at("two.txt")).await,
            Err(WriteError::Link)
        );
        for made in [
            share.make_folder(&at("alias/new")).await,
            share.make_file(&at("alias/new")).await,
            share.rename(&at("copy.bin"), &at("alias/new")).await,
        ] {
            assert_eq!(made, Err(WriteError::Link));
        }
        assert!(!root.join("real/new").exists());
        assert!(root.join("copy.bin").exists());
        assert_eq!(
            std::fs::read(root.join("real/one.txt")).expect("kept"),
            b"one"
        );
    }
}

#[tokio::test]
async fn a_wrong_password_is_refused_never_taken_as_a_guest() {
    let Some(server) = server() else {
        eprintln!("skipped: no Samba to test against");
        return;
    };
    let wrong = tempfile::TempDir::with_prefix("paapeos-smb-wrong-").unwrap();
    let wrong = wrong.path().join("d");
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
}

#[tokio::test]
async fn a_folder_longer_than_list_max_is_read_up_to_it_and_says_so() {
    use paapeos_core::files::LIST_MAX;
    let Some(server) = server() else {
        eprintln!("skipped: no Samba to test against");
        return;
    };
    // The share `big` of the same server, next to `contract`.
    let huge = server.dir.join("big").join("huge");
    if !huge.join("f10002").exists() {
        std::fs::create_dir_all(&huge).expect("the folder");
        for i in 0..LIST_MAX + 3 {
            std::fs::write(huge.join(format!("f{i:05}")), b"").expect("a file");
        }
    }
    let big = Server {
        url: server.url.replace("/contract", "/big"),
        ..server
    };
    let share = smb(
        &big,
        &big.user,
        big.password_file.clone(),
        Encryption::WhenOffered,
    );
    let page = share
        .list(&RelPath::parse("huge").expect("a path"), 0, 10)
        .await
        .expect("the folder");
    assert!(page.truncated);
    assert_eq!(page.total, LIST_MAX);
    assert_eq!(page.entries.len(), 10);
}

#[tokio::test]
async fn a_link_in_a_persons_folder_does_not_lead_to_another_persons() {
    let Some(server) = server() else {
        eprintln!("skipped: no Samba to test against");
        return;
    };
    // The share `people` holds a folder per person, and does not follow
    // links (`follow symlinks = no`); Ana's source is its folder `ana`.
    let homes = server.dir.join("people");
    std::fs::create_dir_all(homes.join("ana")).expect("ana");
    std::fs::create_dir_all(homes.join("bruno")).expect("bruno");
    std::fs::write(homes.join("ana/own.txt"), "ana's").expect("a file");
    std::fs::write(homes.join("bruno/plan.txt"), "bruno's").expect("a file");
    #[cfg(unix)]
    {
        let link = homes.join("ana/x");
        if std::fs::symlink_metadata(&link).is_err() {
            std::os::unix::fs::symlink("../bruno", &link).expect("a link");
        }
    }
    let ana = Server {
        url: server.url.replace("/contract", "/people/ana"),
        ..server
    };
    let share = smb(
        &ana,
        &ana.user,
        ana.password_file.clone(),
        Encryption::WhenOffered,
    );
    let own = share
        .read(&RelPath::parse("own.txt").expect("a path"), 0, 100)
        .await
        .expect("her own file");
    assert_eq!(own.bytes, b"ana's");
    for path in ["x/plan.txt", "x"] {
        let path = RelPath::parse(path).expect("a path");
        assert!(
            matches!(share.item(&path).await, Err(ProviderError::NotFound(_))),
            "{path}"
        );
        assert!(share.read(&path, 0, 100).await.is_err(), "{path}");
    }
    let listed = share
        .list(&RelPath::root(), 0, 100)
        .await
        .expect("her folder");
    let names: Vec<&str> = listed.entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["own.txt"], "a link is listed: {names:?}");
}

#[tokio::test]
async fn a_server_of_smb_2_is_refused_before_the_password_is_sent() {
    let Some(server) = server() else {
        eprintln!("skipped: no Samba to test against");
        return;
    };
    // The same Samba, speaking only SMB 2, next to it on the following port.
    let Some(old) = std::env::var("PAAPEOS_SMB_TEST_SMB2_URL")
        .ok()
        .filter(|url| !url.is_empty())
    else {
        eprintln!("skipped: no SMB 2 server to test against");
        return;
    };
    let wrong = tempfile::TempDir::with_prefix("paapeos-smb2-wrong-").unwrap();
    let wrong = wrong.path().join("d");
    std::fs::write(&wrong, "not-the-password").expect("a file");
    let only_smb2 = Server { url: old, ..server };
    let share = smb(
        &only_smb2,
        &only_smb2.user,
        wrong.clone(),
        Encryption::WhenOffered,
    );
    // With a wrong password, a login would fail first: the answer says SMB 2,
    // so it was refused before any login.
    let error = share.item(&RelPath::root()).await.expect_err("refused");
    assert!(
        matches!(&error, ProviderError::Invalid(message) if message.contains("SMB 2")),
        "{error:?}"
    );
}
