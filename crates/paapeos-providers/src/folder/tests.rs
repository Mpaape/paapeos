use super::*;
use crate::files_contract;

/// A fresh, empty directory for one test.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("paapeos-folder-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[tokio::test]
async fn a_folder_passes_the_contract() {
    let dir = scratch("contract");
    files_contract::write_tree(&dir.join("root"), &dir.join("outside")).unwrap();
    let folder = Folder::new(dir.join("root"));
    files_contract::check(&folder, cfg!(unix)).await;
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn a_missing_root_did_not_answer_it_is_not_empty() {
    let folder = Folder::new(std::env::temp_dir().join("paapeos-folder-nowhere-at-all"));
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
    let dir = scratch("swap");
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
    std::fs::remove_dir_all(&dir).unwrap();
}
