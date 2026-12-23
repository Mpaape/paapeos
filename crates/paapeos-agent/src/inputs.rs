//! A task's inputs, placed in the attempt's scratch directory and checked
//! before anything runs.
//!
//! Inputs are immutable and named by their content, so every machine runs
//! the same thing:
//!
//! - **A bundle** is a tar archive named by its SHA-256. The agent looks it
//!   up in its bundle directory (`bundles/` in its own directory, or the one
//!   given to `run --bundles`, such as a shared mount), as a file named
//!   `sha256-<64 hexadecimal digits>.tar`; a bundle that is not there is
//!   downloaded from the server, with the machine's credential. Either way
//!   the agent copies it beside the scratch directory while hashing the
//!   copy, and refuses the attempt when the digest does not match, before
//!   unpacking or running anything.
//! - **A git commit** is fetched with the machine's `git` (run directly,
//!   never through a shell, only over `https`, `http`, `ssh` and `git`) and
//!   checked out by its full id; the agent refuses the attempt when the
//!   commit it checked out is not the one named.

use crate::exec::{directory_inside, Refusal};
use crate::identity::hex;
use paapeos_client::Client;
use paapeos_core::pool::{Digest, Input, RefusalKind};
use sha2::{Digest as _, Sha256};
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The longest the fetch of one input may take, from a git repository or
/// from the server; the attempt's lease bounds it too.
const FETCH_TIMEOUT: Duration = Duration::from_secs(600);

/// Where the agent gets inputs from.
#[derive(Debug, Clone)]
pub struct Inputs {
    bundles: PathBuf,
    images: Option<PathBuf>,
    server: Option<Client>,
    git: Option<PathBuf>,
    local_git: bool,
}

impl Inputs {
    /// Inputs from the bundle directory `bundles` and, when the machine has
    /// one, the `git` program.
    #[must_use]
    pub fn new(bundles: PathBuf, git: Option<PathBuf>) -> Inputs {
        Inputs {
            bundles,
            images: None,
            server: None,
            git,
            local_git: false,
        }
    }

    /// Keeps the images of virtual machines in `images`.
    #[must_use]
    pub fn with_images(mut self, images: PathBuf) -> Inputs {
        self.images = Some(images);
        self
    }

    /// Downloads a bundle the bundle directory does not have from the
    /// server `client` calls with the machine's credential.
    #[must_use]
    pub fn with_server(mut self, client: Client) -> Inputs {
        self.server = Some(client);
        self
    }

    /// Also fetches git inputs from local paths and `file://` URLs (for
    /// tests).
    #[must_use]
    pub fn with_local_git(mut self) -> Inputs {
        self.local_git = true;
        self
    }

    /// The file in the bundle directory a bundle with `digest` is read
    /// from, when it is there.
    #[must_use]
    pub fn bundle_path(&self, digest: &Digest) -> PathBuf {
        self.bundles
            .join(format!("sha256-{}.tar", digest.sha256_hex()))
    }

    /// Places every one of `inputs` in `scratch`, checking each.
    ///
    /// # Errors
    ///
    /// A [`Refusal`]: `input_mismatch` when content is not what it is named
    /// (the attempt must fail, not run), `input_unavailable` when it cannot
    /// be had here, `unsupported` for a kind or a path the agent does not
    /// take.
    pub async fn place(&self, inputs: &[Input], scratch: &Path) -> Result<(), Refusal> {
        for input in inputs {
            match input {
                Input::Bundle { digest, path } => {
                    let target = target(scratch, path.as_deref())?;
                    let mut source = self.bundle_path(digest);
                    let digest = digest.clone();
                    let staging = staging_dir(scratch);
                    // Removed however this ends, also when the attempt is
                    // stopped in the middle of a download.
                    let _staged = Staged(staging.clone());
                    if let Some(server) = &self.server {
                        if matches!(source.try_exists(), Ok(false)) {
                            source = download(server, &digest, &staging).await?;
                        }
                    }
                    tokio::task::spawn_blocking(move || {
                        place_bundle(&source, &digest, &staging, &target)
                    })
                    .await
                    .map_err(|error| {
                        Refusal::new(RefusalKind::InputUnavailable, error.to_string())
                    })??;
                }
                Input::Git { url, commit, path } => {
                    let target = target(scratch, path.as_deref())?;
                    self.place_git(url, commit, &target).await?;
                }
                _ => {
                    return Err(Refusal::new(
                        RefusalKind::Unsupported,
                        "an input of a kind this agent does not know",
                    ))
                }
            }
        }
        Ok(())
    }

    /// The image `digest` of a virtual machine, checked: from the images
    /// directory, or the bundle directory, or downloaded from the server
    /// into the images directory, where it stays for the next task.
    /// `scratch` is the attempt's.
    ///
    /// # Errors
    ///
    /// A [`Refusal`]: `input_mismatch` when the file is not what it is
    /// named, `input_unavailable` when it cannot be had here.
    pub async fn image(&self, digest: &Digest, scratch: &Path) -> Result<PathBuf, Refusal> {
        let unavailable = |what: String| Refusal::new(RefusalKind::InputUnavailable, what);
        let Some(images) = &self.images else {
            return Err(unavailable("this agent keeps no images".into()));
        };
        let image = images.join(format!("sha256-{}.qcow2", digest.sha256_hex()));
        for kept in [&image, &self.bundle_path(digest)] {
            if kept.is_file() {
                verify(kept.clone(), digest.clone()).await?;
                return Ok(kept.clone());
            }
        }
        let Some(server) = &self.server else {
            return Err(unavailable(format!(
                "image {digest} is not on this machine ({})",
                image.display()
            )));
        };
        let staging = staging_dir(scratch);
        let _staged = Staged(staging.clone());
        let downloaded = download(server, digest, &staging).await?;
        verify(downloaded.clone(), digest.clone()).await?;
        std::fs::create_dir_all(images)
            .and_then(|()| std::fs::rename(&downloaded, &image))
            .map_err(|error| unavailable(format!("cannot keep image {digest}: {error}")))?;
        Ok(image)
    }

    async fn place_git(&self, url: &str, commit: &str, target: &Path) -> Result<(), Refusal> {
        let Some(git) = &self.git else {
            return Err(Refusal::new(
                RefusalKind::InputUnavailable,
                "git is not installed on this machine",
            ));
        };
        let full = matches!(commit.len(), 40 | 64)
            && commit
                .chars()
                .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c));
        if !full {
            return Err(Refusal::new(
                RefusalKind::Unsupported,
                "a git input needs a full commit id",
            ));
        }
        let local = !url.contains("://") && !url.contains('@') || url.starts_with("file:");
        if url.starts_with('-') || url.contains(char::is_whitespace) || (local && !self.local_git) {
            return Err(Refusal::new(
                RefusalKind::Unsupported,
                "a git input is fetched only over https, http, ssh or git",
            ));
        }
        std::fs::create_dir_all(target)
            .map_err(|error| Refusal::new(RefusalKind::InputUnavailable, error.to_string()))?;
        let target_text = target.display().to_string();
        let git = Git {
            program: git.clone(),
            local: self.local_git,
        };
        git.run(&["init", "-q", &target_text]).await?;
        let shallow = git
            .run(&[
                "-C",
                &target_text,
                "fetch",
                "-q",
                "--depth",
                "1",
                "--",
                url,
                commit,
            ])
            .await;
        if shallow.is_err() {
            // Not every server lets a commit be fetched by its id alone.
            git.run(&[
                "-C",
                &target_text,
                "fetch",
                "-q",
                "--",
                url,
                "+refs/heads/*:refs/remotes/source/*",
                "+refs/tags/*:refs/tags/*",
            ])
            .await?;
        }
        git.run(&["-C", &target_text, "checkout", "-q", "--detach", commit])
            .await
            .map_err(|refusal| {
                Refusal::new(
                    RefusalKind::InputUnavailable,
                    format!("commit {commit} is not in {url}: {}", refusal.reason),
                )
            })?;
        let head = git
            .output(&["-C", &target_text, "rev-parse", "HEAD"])
            .await?;
        if head.trim() != commit {
            return Err(Refusal::new(
                RefusalKind::InputMismatch,
                format!("checked out {} instead of commit {commit}", head.trim()),
            ));
        }
        Ok(())
    }
}

/// Where an input goes: its path inside the scratch directory (created, and
/// never through a symbolic link an earlier input made), or the scratch
/// directory itself.
fn target(scratch: &Path, path: Option<&str>) -> Result<PathBuf, Refusal> {
    match path {
        Some(path) => directory_inside(scratch, path),
        None => Ok(scratch.to_path_buf()),
    }
}

/// Where a bundle is copied and checked before it is unpacked: beside the
/// scratch directory, never inside it, where an earlier input could have
/// put a symbolic link by that name.
fn staging_dir(scratch: &Path) -> PathBuf {
    let name = scratch
        .file_name()
        .map_or_else(|| "attempt".into(), |name| name.to_string_lossy());
    scratch
        .parent()
        .unwrap_or(scratch)
        .join(format!("{name}.inputs"))
}

/// A staging directory, removed when dropped.
struct Staged(PathBuf);

impl Drop for Staged {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Writes what the server sends for the bundle `digest` into a file in
/// `staging`, unchecked: [`place_bundle`] reads it as it reads any other.
async fn download(server: &Client, digest: &Digest, staging: &Path) -> Result<PathBuf, Refusal> {
    let unavailable = |what: String| Refusal::new(RefusalKind::InputUnavailable, what);
    std::fs::create_dir_all(staging).map_err(|error| unavailable(error.to_string()))?;
    let path = staging.join(format!("{}.download", digest.sha256_hex()));
    let mut file = std::fs::File::create(&path).map_err(|error| unavailable(error.to_string()))?;
    server
        .pool_get_bundle(digest, &mut file, FETCH_TIMEOUT)
        .await
        .map_err(|error| {
            unavailable(format!(
                "bundle {digest} is not on this machine and could not be downloaded from the \
                 server: {error}"
            ))
        })?;
    Ok(path)
}

/// Checks that the content of `file` is what `digest` names.
async fn verify(file: PathBuf, digest: Digest) -> Result<(), Refusal> {
    let unavailable = |error: String| {
        Refusal::new(
            RefusalKind::InputUnavailable,
            format!("cannot read an image: {error}"),
        )
    };
    let actual = tokio::task::spawn_blocking(move || {
        let mut file = std::fs::File::open(file)?;
        let mut hasher = Sha256::new();
        let mut buffer = vec![0u8; 1 << 20];
        loop {
            let read = file.read(&mut buffer)?;
            if read == 0 {
                return Ok::<_, std::io::Error>(hex(&hasher.finalize()));
            }
            hasher.update(&buffer[..read]);
        }
    })
    .await
    .map_err(|error| unavailable(error.to_string()))?
    .map_err(|error| unavailable(error.to_string()))?;
    digest
        .verify_sha256(&actual)
        .map_err(|mismatch| Refusal::new(RefusalKind::InputMismatch, mismatch.to_string()))
}

/// Copies the bundle at `source` to `staging` while hashing the copy,
/// checks the digest, then unpacks the copy (never the original, which
/// could change meanwhile) into `target`.
fn place_bundle(
    source: &Path,
    digest: &Digest,
    staging: &Path,
    target: &Path,
) -> Result<(), Refusal> {
    let unavailable = |what: String| Refusal::new(RefusalKind::InputUnavailable, what);
    let mut input = std::fs::File::open(source).map_err(|error| {
        unavailable(format!(
            "bundle {digest} is not on this machine ({}): {error}",
            source.display()
        ))
    })?;
    std::fs::create_dir_all(staging).map_err(|error| unavailable(error.to_string()))?;
    let copy_path = staging.join(format!("{}.tar", digest.sha256_hex()));
    let mut copy =
        std::fs::File::create(&copy_path).map_err(|error| unavailable(error.to_string()))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let read = input
            .read(&mut buffer)
            .map_err(|error| unavailable(format!("reading bundle {digest}: {error}")))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        copy.write_all(&buffer[..read])
            .map_err(|error| unavailable(error.to_string()))?;
    }
    drop(copy);
    let result = digest
        .verify_sha256(&hex(&hasher.finalize()))
        .map_err(|mismatch| Refusal::new(RefusalKind::InputMismatch, mismatch.to_string()))
        .and_then(|()| {
            std::fs::create_dir_all(target).map_err(|error| unavailable(error.to_string()))?;
            let file =
                std::fs::File::open(&copy_path).map_err(|error| unavailable(error.to_string()))?;
            let mut archive = tar::Archive::new(file);
            archive.set_preserve_permissions(false);
            archive.set_unpack_xattrs(false);
            archive.unpack(target).map_err(|error| {
                Refusal::new(
                    RefusalKind::Unsupported,
                    format!("bundle {digest} is not a tar archive this agent can unpack: {error}"),
                )
            })
        });
    let _ = std::fs::remove_dir_all(staging);
    result
}

/// The machine's `git`, run directly with a bounded time and no prompt.
struct Git {
    program: PathBuf,
    local: bool,
}

impl Git {
    fn command(&self, args: &[&str]) -> tokio::process::Command {
        let mut command = tokio::process::Command::new(&self.program);
        // Only network transports; never `ext::` or another program.
        command.args([
            "-c",
            "protocol.allow=never",
            "-c",
            "protocol.https.allow=always",
            "-c",
            "protocol.http.allow=always",
            "-c",
            "protocol.ssh.allow=always",
            "-c",
            "protocol.git.allow=always",
            // The files are the commit's bytes on every system: no line-ending
            // conversion from the machine's own git configuration.
            "-c",
            "core.autocrlf=false",
        ]);
        if self.local {
            command.args(["-c", "protocol.file.allow=always"]);
        }
        command
            .args(args)
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true);
        command
    }

    async fn output(&self, args: &[&str]) -> Result<String, Refusal> {
        let output = tokio::time::timeout(FETCH_TIMEOUT, self.command(args).output())
            .await
            .map_err(|_| Refusal::new(RefusalKind::InputUnavailable, "git took too long"))?
            .map_err(|error| {
                Refusal::new(
                    RefusalKind::InputUnavailable,
                    format!("cannot run git: {error}"),
                )
            })?;
        if output.status.success() {
            Ok(String::from_utf8_lossy(&output.stdout).into_owned())
        } else {
            let reason: String = String::from_utf8_lossy(&output.stderr)
                .trim()
                .chars()
                .take(512)
                .collect();
            Err(Refusal::new(
                RefusalKind::InputUnavailable,
                format!("git failed: {reason}"),
            ))
        }
    }

    async fn run(&self, args: &[&str]) -> Result<(), Refusal> {
        self.output(args).await.map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::TempDir;

    /// A tar archive holding `files`, and its digest.
    fn bundle(files: &[(&str, &str)]) -> (Vec<u8>, Digest) {
        let mut builder = tar::Builder::new(Vec::new());
        for (name, text) in files {
            let mut header = tar::Header::new_gnu();
            header.set_size(text.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder
                .append_data(&mut header, name, text.as_bytes())
                .unwrap();
        }
        let bytes = builder.into_inner().unwrap();
        let digest = format!("sha256:{}", hex(&Sha256::digest(&bytes)))
            .parse()
            .unwrap();
        (bytes, digest)
    }

    fn inputs(dir: &TempDir) -> Inputs {
        let bundles = dir.0.join("bundles");
        std::fs::create_dir_all(&bundles).unwrap();
        Inputs::new(bundles, None)
    }

    #[tokio::test]
    async fn a_bundle_is_checked_then_unpacked() {
        let dir = TempDir::new("bundle");
        let inputs = inputs(&dir);
        let (bytes, digest) = bundle(&[("src/main.rs", "fn main() {}\n")]);
        std::fs::write(inputs.bundle_path(&digest), &bytes).unwrap();
        let scratch = dir.0.join("scratch");
        std::fs::create_dir_all(&scratch).unwrap();
        let input = Input::Bundle {
            digest,
            path: Some("project".into()),
        };
        inputs.place(&[input], &scratch).await.unwrap();
        assert_eq!(
            std::fs::read_to_string(scratch.join("project/src/main.rs")).unwrap(),
            "fn main() {}\n"
        );
        assert!(!staging_dir(&scratch).exists());
        assert_eq!(std::fs::read_dir(&scratch).unwrap().count(), 1);
    }

    /// A4: a bundle whose content is not what its digest names is refused
    /// before anything of it is unpacked.
    #[tokio::test]
    async fn a_tampered_bundle_is_refused_before_anything_is_unpacked() {
        let dir = TempDir::new("tampered");
        let inputs = inputs(&dir);
        let (_, digest) = bundle(&[("run.sh", "echo honest\n")]);
        let (tampered, _) = bundle(&[("run.sh", "echo tampered\n")]);
        std::fs::write(inputs.bundle_path(&digest), tampered).unwrap();
        let scratch = dir.0.join("scratch");
        std::fs::create_dir_all(&scratch).unwrap();
        let refusal = inputs
            .place(&[Input::Bundle { digest, path: None }], &scratch)
            .await
            .unwrap_err();
        assert_eq!(refusal.kind, RefusalKind::InputMismatch);
        assert!(!scratch.join("run.sh").exists());
        assert_eq!(std::fs::read_dir(&scratch).unwrap().count(), 0);
    }

    #[tokio::test]
    async fn an_image_is_found_by_its_content_and_checked() {
        let dir = TempDir::new("image");
        let (images, bundles) = (dir.0.join("images"), dir.0.join("bundles"));
        std::fs::create_dir_all(&images).unwrap();
        std::fs::create_dir_all(&bundles).unwrap();
        let scratch = dir.0.join("1-1-1");
        let digest: Digest = format!("sha256:{}", hex(&Sha256::digest(b"a system")))
            .parse()
            .unwrap();
        let inputs = Inputs::new(bundles, None).with_images(images.clone());
        let missing = inputs.image(&digest, &scratch).await.unwrap_err();
        assert_eq!(missing.kind, RefusalKind::InputUnavailable);
        // Sent as a bundle, it is one file by its content too.
        std::fs::write(inputs.bundle_path(&digest), b"a system").unwrap();
        assert_eq!(
            inputs.image(&digest, &scratch).await.unwrap(),
            inputs.bundle_path(&digest)
        );
        let image = images.join(format!("sha256-{}.qcow2", digest.sha256_hex()));
        std::fs::write(&image, b"another system").unwrap();
        let changed = inputs.image(&digest, &scratch).await.unwrap_err();
        assert_eq!(changed.kind, RefusalKind::InputMismatch);
        std::fs::write(&image, b"a system").unwrap();
        assert_eq!(inputs.image(&digest, &scratch).await.unwrap(), image);
    }

    /// An input that makes a symbolic link out of the scratch directory
    /// cannot lead a later input, nor the working directory, through it:
    /// nothing is written outside.
    #[cfg(unix)]
    #[tokio::test]
    async fn an_input_cannot_escape_through_a_link_an_earlier_one_made() {
        let dir = TempDir::new("link");
        let inputs = inputs(&dir);
        let outside = dir.0.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        // The first bundle holds `link`, pointing out of the scratch.
        let mut builder = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Symlink);
        header.set_size(0);
        header.set_mode(0o777);
        builder.append_link(&mut header, "link", &outside).unwrap();
        let linked = builder.into_inner().unwrap();
        let link_digest: Digest = format!("sha256:{}", hex(&Sha256::digest(&linked)))
            .parse()
            .unwrap();
        std::fs::write(inputs.bundle_path(&link_digest), &linked).unwrap();
        let (payload, payload_digest) = bundle(&[("planted.txt", "from the task\n")]);
        std::fs::write(inputs.bundle_path(&payload_digest), &payload).unwrap();

        let scratch = dir.0.join("scratch");
        std::fs::create_dir_all(&scratch).unwrap();
        let refusal = inputs
            .place(
                &[
                    Input::Bundle {
                        digest: link_digest,
                        path: None,
                    },
                    Input::Bundle {
                        digest: payload_digest,
                        path: Some("link/payload".into()),
                    },
                ],
                &scratch,
            )
            .await
            .unwrap_err();
        assert_eq!(refusal.kind, RefusalKind::Unsupported, "{}", refusal.reason);
        assert_eq!(
            std::fs::read_dir(&outside).unwrap().count(),
            0,
            "nothing was written outside the scratch directory"
        );

        // The working directory of a process cannot go through it either.
        let mut spec = paapeos_core::pool::ProcessSpec::new("tool");
        spec.workdir = Some("link/work".into());
        let job = crate::exec::Job {
            attempt: paapeos_core::pool::AttemptRef {
                task: paapeos_core::pool::TaskId(1),
                generation: 1,
                machine: paapeos_core::pool::MachineId(1),
                incarnation: 1,
            },
            spec: paapeos_core::pool::TaskSpec::Process(spec),
            env: Vec::new(),
            scratch: scratch.clone(),
            image: None,
            artifacts: None,
            requirements: paapeos_core::pool::Requirements::default(),
            gpus: Vec::new(),
            machine_gpus: Vec::new(),
        };
        let refused = crate::exec::Executor::prepare(
            &crate::exec::ProcessExecutor::with_search_path(None),
            &job,
        )
        .unwrap_err();
        assert_eq!(refused.kind, RefusalKind::Unsupported);
        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
    }

    #[tokio::test]
    async fn a_missing_bundle_or_a_bad_path_is_refused() {
        let dir = TempDir::new("missing");
        let inputs = inputs(&dir);
        let scratch = dir.0.join("scratch");
        std::fs::create_dir_all(&scratch).unwrap();
        let (_, digest) = bundle(&[("a", "b")]);
        let missing = inputs
            .place(
                &[Input::Bundle {
                    digest: digest.clone(),
                    path: None,
                }],
                &scratch,
            )
            .await
            .unwrap_err();
        assert_eq!(missing.kind, RefusalKind::InputUnavailable);
        let outside = inputs
            .place(
                &[Input::Bundle {
                    digest,
                    path: Some("../escape".into()),
                }],
                &scratch,
            )
            .await
            .unwrap_err();
        assert_eq!(outside.kind, RefusalKind::Unsupported);
        let no_git = inputs
            .place(
                &[Input::Git {
                    url: "https://git.example.org/app.git".into(),
                    commit: "a".repeat(40),
                    path: None,
                }],
                &scratch,
            )
            .await
            .unwrap_err();
        assert_eq!(no_git.kind, RefusalKind::InputUnavailable);
    }

    /// A server that cannot be reached leaves the bundle unavailable, and
    /// nothing of the download behind.
    #[tokio::test]
    async fn a_download_that_fails_is_unavailable_and_leaves_nothing() {
        let dir = TempDir::new("unreachable");
        let client =
            Client::new(paapeos_client::ClientConfig::new("http://127.0.0.1:1").unwrap()).unwrap();
        let inputs = inputs(&dir).with_server(client);
        let scratch = dir.0.join("scratch");
        std::fs::create_dir_all(&scratch).unwrap();
        let (_, digest) = bundle(&[("a", "b")]);
        let refusal = inputs
            .place(&[Input::Bundle { digest, path: None }], &scratch)
            .await
            .unwrap_err();
        assert_eq!(refusal.kind, RefusalKind::InputUnavailable);
        assert!(
            refusal.reason.contains("could not be downloaded"),
            "{}",
            refusal.reason
        );
        assert!(!staging_dir(&scratch).exists());
    }

    #[tokio::test]
    async fn a_git_input_is_the_commit_it_names() {
        let path = std::env::var_os("PATH");
        let Some(git) = crate::exec::find_program("git", path.as_deref()) else {
            eprintln!("git is not installed: skipped");
            return;
        };
        let dir = TempDir::new("git");
        let repo = dir.0.join("repo");
        let run = |args: &[&str]| {
            let status = std::process::Command::new(&git)
                .args(args)
                .current_dir(&repo)
                .env("GIT_AUTHOR_NAME", "Test")
                .env("GIT_AUTHOR_EMAIL", "test@example.org")
                .env("GIT_COMMITTER_NAME", "Test")
                .env("GIT_COMMITTER_EMAIL", "test@example.org")
                .stdout(std::process::Stdio::null())
                .status()
                .unwrap();
            assert!(status.success(), "git {args:?}");
        };
        std::fs::create_dir_all(&repo).unwrap();
        run(&["init", "-q", "-b", "main"]);
        std::fs::write(repo.join("file.txt"), "one\n").unwrap();
        run(&["add", "file.txt"]);
        run(&["commit", "-q", "-m", "one"]);
        let first = String::from_utf8(
            std::process::Command::new(&git)
                .args(["rev-parse", "HEAD"])
                .current_dir(&repo)
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap()
        .trim()
        .to_string();
        std::fs::write(repo.join("file.txt"), "two\n").unwrap();
        run(&["commit", "-q", "-am", "two"]);

        let scratch = dir.0.join("scratch");
        std::fs::create_dir_all(&scratch).unwrap();
        let url = format!("file://{}", repo.display());
        let strict = Inputs::new(dir.0.join("bundles"), Some(git.clone()));
        let refused = strict
            .place(
                &[Input::Git {
                    url: url.clone(),
                    commit: first.clone(),
                    path: None,
                }],
                &scratch,
            )
            .await
            .unwrap_err();
        assert_eq!(refused.kind, RefusalKind::Unsupported, "no local transport");

        let inputs = strict.with_local_git();
        inputs
            .place(
                &[Input::Git {
                    url: url.clone(),
                    commit: first.clone(),
                    path: Some("src".into()),
                }],
                &scratch,
            )
            .await
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(scratch.join("src/file.txt")).unwrap(),
            "one\n",
            "the named commit, not the newest"
        );
        let unknown = inputs
            .place(
                &[Input::Git {
                    url,
                    commit: "0".repeat(40),
                    path: Some("other".into()),
                }],
                &scratch,
            )
            .await
            .unwrap_err();
        assert_eq!(unknown.kind, RefusalKind::InputUnavailable);
    }
}
