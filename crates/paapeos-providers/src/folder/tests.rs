use super::*;
use crate::files_contract;

/// A fresh, empty directory for one test.
fn scratch(files: &tempfile::TempDir, name: &str) -> PathBuf {
    let dir = files
        .path()
        .join(format!("paapeos-folder-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[tokio::test]
async fn a_folder_passes_the_contract() {
    let files = tempfile::TempDir::with_prefix("paapeos-folder-").unwrap();
    let dir = scratch(&files, "contract");
    files_contract::write_tree(&dir.join("root"), &dir.join("outside")).unwrap();
    let folder = Folder::new(dir.join("root"));
    files_contract::check(&folder, cfg!(unix)).await;
}

#[tokio::test]
async fn a_folder_passes_the_contract_of_writing() {
    let files = tempfile::TempDir::with_prefix("paapeos-folder-").unwrap();
    let dir = scratch(&files, "writes");
    let folder = Folder::new(dir.clone());
    files_contract::check_writes(&folder, &folder, &dir).await;
}

#[cfg(unix)]
#[tokio::test]
async fn nothing_is_written_through_a_link_that_leads_out() {
    use paapeos_core::files::{FileEditor, WriteError};
    let files = tempfile::TempDir::with_prefix("paapeos-folder-").unwrap();
    let dir = scratch(&files, "out");
    let (root, outside) = (dir.join("root"), dir.join("outside"));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("secret.txt"), "secret").unwrap();
    std::fs::write(root.join("mine.txt"), "mine").unwrap();
    std::os::unix::fs::symlink(&outside, root.join("way")).unwrap();
    std::os::unix::fs::symlink(outside.join("new.txt"), root.join("hole")).unwrap();
    let folder = Folder::new(root.clone());
    let at = |text: &str| RelPath::parse(text).unwrap();

    assert!(folder.make_folder(&at("way/new")).await.is_err());
    assert!(folder.make_file(&at("way/new.txt")).await.is_err());
    assert!(folder
        .write(&at("way/secret.txt"), 0, b"x".to_vec())
        .await
        .is_err());
    assert!(folder
        .rename(&at("mine.txt"), &at("way/mine.txt"))
        .await
        .is_err());
    assert!(folder
        .rename(&at("way/secret.txt"), &at("taken.txt"))
        .await
        .is_err());
    assert!(folder.erase(&at("way/secret.txt")).await.is_err());
    // A name that is a link is a taken name, and is written through neither.
    assert_eq!(folder.make_file(&at("hole")).await, Err(WriteError::Exists));
    assert!(folder.write(&at("hole"), 0, b"x".to_vec()).await.is_err());
    // The link itself goes to the trash or away; what it leads to stays.
    folder.erase(&at("way")).await.unwrap();
    assert_eq!(
        std::fs::read(outside.join("secret.txt")).unwrap(),
        b"secret"
    );
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 1);
    assert!(root.join("mine.txt").exists());
}

#[cfg(unix)]
#[tokio::test]
async fn a_folder_the_system_lets_nobody_write_says_so() {
    use paapeos_core::files::{FileEditor, WriteError};
    use std::os::unix::fs::PermissionsExt;
    let files = tempfile::TempDir::with_prefix("paapeos-folder-").unwrap();
    let dir = scratch(&files, "locked");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
    // The superuser writes anywhere: there is nothing to see as one.
    if std::fs::write(dir.join("probe"), "").is_ok() {
        return;
    }
    let made = Folder::new(dir.clone())
        .make_folder(&RelPath::parse("new").unwrap())
        .await;
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(made, Err(WriteError::Denied));
}

#[tokio::test]
async fn a_missing_root_did_not_answer_it_is_not_empty() {
    let files = tempfile::TempDir::with_prefix("paapeos-folder-").unwrap();
    let folder = Folder::new(files.path().join("nowhere-at-all"));
    let listed = folder.list(&RelPath::root(), 0, 10).await;
    assert!(
        matches!(listed, Err(ProviderError::Unreachable(_))),
        "{listed:?}"
    );
    let message = listed.unwrap_err().to_string();
    assert!(
        !message.contains("nowhere"),
        "an error names a path: {message}"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_link_swapped_during_a_read_fails_the_next_piece() {
    let files = tempfile::TempDir::with_prefix("paapeos-folder-").unwrap();
    let dir = scratch(&files, "swap");
    let root = dir.join("root");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(dir.join("outside")).unwrap();
    let inside: Vec<u8> = vec![b'i'; CHUNK_MAX * 2];
    std::fs::write(root.join("real.bin"), &inside).unwrap();
    std::fs::write(dir.join("outside/secret.bin"), vec![b's'; CHUNK_MAX * 2]).unwrap();
    std::os::unix::fs::symlink("real.bin", root.join("swap.bin")).unwrap();

    let folder = Folder::new(root.clone());
    let at = RelPath::parse("swap.bin").unwrap();
    let first = folder.read(&at, 0, CHUNK_MAX).await.unwrap();
    assert_eq!(first.bytes, inside[..CHUNK_MAX]);

    // The link now leads out of the root.
    std::fs::remove_file(root.join("swap.bin")).unwrap();
    std::os::unix::fs::symlink(dir.join("outside/secret.bin"), root.join("swap.bin")).unwrap();
    let second = folder.read(&at, CHUNK_MAX as u64, CHUNK_MAX).await;
    assert!(
        matches!(second, Err(ProviderError::NotFound(_))),
        "{second:?}"
    );

    // A link to a parent by `..` inside the root's tree is refused as well.
    std::os::unix::fs::symlink("../outside", root.join("up")).unwrap();
    assert!(folder.item(&RelPath::parse("up").unwrap()).await.is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_folder_that_hangs_holds_at_most_a_few_threads() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static STARTED: AtomicUsize = AtomicUsize::new(0);
    let files = tempfile::TempDir::with_prefix("paapeos-folder-").unwrap();
    let mut folder = Folder::new(files.path().to_path_buf());
    folder.stall = Some(|| {
        STARTED.fetch_add(1, Ordering::SeqCst);
        // The system does not answer for a while.
        std::thread::sleep(std::time::Duration::from_millis(400));
    });
    // Callers give up after 20 ms, again and again.
    let calls = (0..16).map(|_| {
        let folder = folder.clone();
        async move {
            tokio::time::timeout(
                std::time::Duration::from_millis(20),
                folder.item(&RelPath::root()),
            )
            .await
        }
    });
    let answers = futures::future::join_all(calls).await;
    assert!(answers.iter().all(Result::is_err), "every caller gave up");
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let threads = STARTED.load(Ordering::SeqCst);
    assert!(
        threads <= THREADS_MAX,
        "{threads} threads held by callers that left"
    );
    // Once the system answers, the folder serves again.
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    folder.stall = None;
    assert!(folder.item(&RelPath::root()).await.is_ok());
}
