//! A task's artifacts (ADR 29): after a successful run, every regular file
//! of the directory the task named is sent to the server, in pieces, with
//! its SHA-256, while the attempt is still current.
//!
//! Symbolic links are never followed, so a task cannot make the agent send
//! a file from outside its scratch directory. A name the server would
//! refuse, too many files, or a directory that escapes the scratch space
//! fail the attempt: a build whose result is lost is not a success.

use crate::identity::hex;
use paapeos_client::{Client, ClientError};
use paapeos_core::api::pool::ArtifactPiece;
use paapeos_core::pool::{
    valid_artifact_name, AttemptRef, ARTIFACTS_MAX, ARTIFACT_PIECE_MAX_BYTES,
};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// How many times one piece is sent before the attempt gives up on it.
const TRIES: u32 = 8;

/// The files to send: their name and path, in name order.
///
/// # Errors
///
/// A sentence that says why the directory cannot be sent.
pub fn collect(scratch: &Path, dir: &str) -> Result<Vec<(String, PathBuf)>, String> {
    let root = scratch.join(dir);
    // Every part of the way must be a real directory, never a link.
    let mut at = scratch.to_path_buf();
    for part in Path::new(dir).components() {
        at.push(part);
        match std::fs::symlink_metadata(&at) {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => return Err(format!("the artifact directory {dir} is not a directory")),
            Err(_) => return Err(format!("the task left no artifact directory {dir}")),
        }
    }
    let mut found = Vec::new();
    walk(&root, &root, &mut found).map_err(|error| format!("cannot read {dir}: {error}"))?;
    found.sort();
    if found.len() > ARTIFACTS_MAX {
        return Err(format!(
            "the task left {} files in {dir}; at most {ARTIFACTS_MAX} are kept",
            found.len()
        ));
    }
    if let Some((name, _)) = found.iter().find(|(name, _)| !valid_artifact_name(name)) {
        return Err(format!(
            "the artifact {name:?} has a name the server does not keep: letters, digits, . _ and -"
        ));
    }
    Ok(found)
}

fn walk(base: &Path, dir: &Path, found: &mut Vec<(String, PathBuf)>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        let meta = std::fs::symlink_metadata(&path)?;
        if meta.is_dir() {
            walk(base, &path, found)?;
        } else if meta.is_file() {
            let name = path
                .strip_prefix(base)
                .map(|relative| relative.to_string_lossy().replace('\\', "/"))
                .unwrap_or_default();
            found.push((name, path));
        }
        // A link, a socket or a device is left behind.
    }
    Ok(())
}

/// The SHA-256 of the file at `path`.
fn digest(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            return Ok(hex(&hasher.finalize()));
        }
        hasher.update(&buffer[..read]);
    }
}

/// Sends every file of `dir` in `scratch` as an artifact of `attempt`.
///
/// # Errors
///
/// A sentence for the attempt's report: what could not be sent and why.
pub async fn upload(
    client: &Client,
    attempt: AttemptRef,
    scratch: &Path,
    dir: &str,
) -> Result<usize, String> {
    let files = {
        let (scratch, dir) = (scratch.to_path_buf(), dir.to_string());
        tokio::task::spawn_blocking(move || collect(&scratch, &dir))
            .await
            .map_err(|error| error.to_string())??
    };
    for (name, path) in &files {
        send_file(client, attempt, name, path).await?;
    }
    Ok(files.len())
}

async fn send_file(
    client: &Client,
    attempt: AttemptRef,
    name: &str,
    path: &Path,
) -> Result<(), String> {
    let fail = |error: std::io::Error| format!("cannot read the artifact {name}: {error}");
    let sum = {
        let path = path.to_path_buf();
        tokio::task::spawn_blocking(move || digest(&path))
            .await
            .map_err(|error| error.to_string())?
            .map_err(fail)?
    };
    let size = std::fs::metadata(path).map_err(fail)?.len();
    let mut file = std::fs::File::open(path).map_err(fail)?;
    let mut offset = 0u64;
    loop {
        let mut piece = vec![0u8; ARTIFACT_PIECE_MAX_BYTES];
        let read = read_full(&mut file, &mut piece).map_err(fail)?;
        piece.truncate(read);
        let last = offset + read as u64 >= size || read == 0;
        let request = ArtifactPiece {
            task: attempt.task.0,
            generation: attempt.generation,
            machine: attempt.machine.0,
            incarnation: attempt.incarnation,
            name: name.to_string(),
            offset,
            sha256: last.then(|| sum.clone()),
        };
        send_piece(client, &request, piece).await?;
        offset += read as u64;
        if last {
            return Ok(());
        }
    }
}

/// Fills `buffer` as far as the file goes.
fn read_full(file: &mut std::fs::File, buffer: &mut [u8]) -> std::io::Result<usize> {
    let mut filled = 0;
    while filled < buffer.len() {
        let read = file.read(&mut buffer[filled..])?;
        if read == 0 {
            break;
        }
        filled += read;
    }
    Ok(filled)
}

async fn send_piece(
    client: &Client,
    request: &ArtifactPiece,
    piece: Vec<u8>,
) -> Result<(), String> {
    let mut wait = Duration::from_millis(500);
    for _ in 0..TRIES {
        match client.pool_put_artifact(request, piece.clone()).await {
            Ok(_) => return Ok(()),
            Err(ClientError::Unreachable(_) | ClientError::Timeout(_)) => {
                tokio::time::sleep(wait).await;
                wait = (wait * 2).min(Duration::from_secs(10));
            }
            Err(error) => {
                return Err(format!(
                    "the server did not keep the artifact {}: {error}",
                    request.name
                ))
            }
        }
    }
    Err(format!(
        "the artifact {} could not be sent: the server did not answer",
        request.name
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_regular_files_inside_the_directory_are_collected() {
        let scratch = std::env::temp_dir().join(format!("paapeos-art-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&scratch);
        std::fs::create_dir_all(scratch.join("out/web")).unwrap();
        std::fs::write(scratch.join("out/game.x86_64"), b"elf").unwrap();
        std::fs::write(scratch.join("out/web/index.html"), b"<html>").unwrap();
        std::fs::write(scratch.join("secret.txt"), b"no").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(scratch.join("secret.txt"), scratch.join("out/link")).unwrap();
        let found = collect(&scratch, "out").unwrap();
        let names: Vec<&str> = found.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["game.x86_64", "web/index.html"]);
        assert!(collect(&scratch, "missing")
            .unwrap_err()
            .contains("no artifact directory"));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/etc", scratch.join("escape")).unwrap();
            assert!(
                collect(&scratch, "escape").is_err(),
                "a linked directory is not followed"
            );
        }
        std::fs::write(scratch.join("out/bad name"), b"x").unwrap();
        assert!(collect(&scratch, "out").unwrap_err().contains("bad name"));
        let _ = std::fs::remove_dir_all(&scratch);
    }
}
