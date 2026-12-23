//! The television's module, for whoever packs it: a directory `wasm-bindgen`
//! wrote, or the module file of a release (`paapeos-tv-module-X.Y.Z.zip`),
//! which holds everything a package is made of. Without one, the file of this
//! version is taken from its release, once that is proven signed.
//!
//! The file is written by `paapeos-tv-module` (`crates/paapeos-release`):
//! `app/` has the page, the manifest and the picture of the Samsung package,
//! `module/` what `wasm-bindgen` wrote, and `android/` the host, the manifest
//! and the pictures of the Android TV application.

use super::PackError;
use crate::CliError;
use paapeos_provenance::download::{self, Source};
use std::io::{Cursor, IsTerminal, Read};
use std::path::{Path, PathBuf};
use tempfile::TempDir;

/// Most bytes of a module file.
const FILE_MAX: usize = 32 << 20;
/// Most bytes of what it holds, unpacked.
const UNPACKED_MAX: u64 = 128 << 20;
/// What the file holds that a package is made of.
const PARTS: [&str; 3] = ["app", "module", "android"];

/// Where a package is made from. What was unpacked goes when this does.
#[derive(Debug)]
pub struct Parts {
    /// The page, the manifest and the style sheet.
    pub app: PathBuf,
    /// The module and its glue.
    pub module: PathBuf,
    /// The Android host sources and manifest.
    pub android: PathBuf,
    /// What was unpacked, if anything was.
    _unpacked: Option<TempDir>,
}

impl Parts {
    /// The parts of `module`, a directory or a module file. A directory of
    /// `wasm-bindgen`'s has the module alone: the rest is this repository's.
    ///
    /// # Errors
    ///
    /// [`PackError`] when it is neither, or the file is not a module file.
    pub fn of(module: &Path) -> Result<Parts, PackError> {
        if module.is_dir() {
            return Ok(Parts::inside(module, None));
        }
        let bytes =
            std::fs::read(module).map_err(|error| PackError::Read(module.to_owned(), error))?;
        Parts::unpacked(&bytes, &module.display().to_string())
    }

    fn inside(directory: &Path, unpacked: Option<TempDir>) -> Parts {
        if PARTS.iter().all(|part| directory.join(part).is_dir()) {
            let [app, module, android] = PARTS.map(|part| directory.join(part));
            return Parts {
                app,
                module,
                android,
                _unpacked: unpacked,
            };
        }
        Parts {
            app: PathBuf::from("crates/paapeos-tv/app"),
            module: directory.to_owned(),
            android: PathBuf::from("crates/paapeos-tv/android"),
            _unpacked: unpacked,
        }
    }

    /// The parts in the bytes of a module file, which messages call `name`.
    fn unpacked(bytes: &[u8], name: &str) -> Result<Parts, PackError> {
        let refused = |why: String| PackError::Setting(format!("{name}: {why}"));
        let directory = TempDir::with_prefix("paapeos-tv-")
            .map_err(|error| PackError::Read(std::env::temp_dir(), error))?;
        let mut archive = zip::ZipArchive::new(Cursor::new(bytes))
            .map_err(|error| refused(format!("is not a module file ({error})")))?;
        let mut left = UNPACKED_MAX;
        for at in 0..archive.len() {
            let mut entry = archive
                .by_index(at)
                .map_err(|error| refused(error.to_string()))?;
            // A name that leaves the directory has no path here.
            let path = entry
                .enclosed_name()
                .ok_or_else(|| refused(format!("holds the unsafe name {:?}", entry.name())))?;
            if entry.is_dir() || !PARTS.iter().any(|part| path.starts_with(part)) {
                continue;
            }
            let to = directory.path().join(&path);
            let failed = |error| PackError::Read(to.clone(), error);
            if let Some(parent) = to.parent() {
                std::fs::create_dir_all(parent).map_err(failed)?;
            }
            let mut file = std::fs::File::create_new(&to).map_err(failed)?;
            let size =
                std::io::copy(&mut (&mut entry).take(left + 1), &mut file).map_err(failed)?;
            left = left
                .checked_sub(size)
                .ok_or_else(|| refused(format!("holds more than {UNPACKED_MAX} bytes")))?;
        }
        if let Some(missing) = PARTS
            .iter()
            .find(|part| !directory.path().join(part).is_dir())
        {
            return Err(refused(format!(
                "is not a module file: it has no {missing}/"
            )));
        }
        let root = directory.path().to_owned();
        Ok(Parts::inside(&root, Some(directory)))
    }
}

/// The parts a command packs: those of `module`, else those of the release
/// of this version, asked for first unless `yes`.
///
/// # Errors
///
/// [`CliError::Usage`] with the reason there are none.
pub async fn parts(module: Option<&Path>, yes: bool) -> Result<Parts, CliError> {
    let refused = |error: PackError| CliError::Usage(error.to_string());
    if let Some(module) = module {
        return Parts::of(module).map_err(refused);
    }
    let source = Source::own();
    let version = env!("CARGO_PKG_VERSION");
    if !yes {
        let what = format!(
            "{} of the release {version}, from {}",
            name(version),
            source.url
        );
        if !std::io::stdin().is_terminal() {
            return Err(CliError::Usage(format!(
                "no --module: give one, or --yes to download {what}"
            )));
        }
        if !crate::commands::confirm(&format!("Download {what}? [y/N] "))? {
            return Err(CliError::Usage(
                "nothing was downloaded: give the module with --module".to_owned(),
            ));
        }
    }
    let bytes = fetch(&source, version).await.map_err(|error| {
        CliError::Usage(format!(
            "{error}\nA module built here, or a file downloaded by hand, is given with --module."
        ))
    })?;
    Parts::unpacked(&bytes, &name(version)).map_err(refused)
}

/// The module file of `version`, as its release calls it.
fn name(version: &str) -> String {
    format!("paapeos-tv-module-{version}.zip")
}

/// The module file of `version`, once its release is proven signed and it is
/// the one that release lists.
async fn fetch(source: &Source, version: &str) -> Result<Vec<u8>, String> {
    let http = source.client(concat!("paapeos/", env!("CARGO_PKG_VERSION")))?;
    let release = source.release(&http, version).await?;
    eprintln!("SHA256SUMS is signed by {}", release.signer);
    download::file(&http, &release, &name(version), FILE_MAX).await
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use paapeos_provenance::testing::{sign, Signing};
    use sha2::{Digest, Sha256};
    use std::io::Write;

    /// A module file with these entries.
    pub fn file(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in entries {
            writer
                .start_file(*name, zip::write::SimpleFileOptions::default())
                .expect("an entry");
            writer.write_all(bytes).expect("its bytes");
        }
        writer.finish().expect("a file").into_inner()
    }

    const WHOLE: [(&str, &[u8]); 4] = [
        ("LICENSE", b"the licence"),
        ("android/java/org/Main.java", b"class"),
        ("app/index.html", b"<html>"),
        ("module/paapeos_tv_bg.wasm", b"\0asm"),
    ];

    #[test]
    fn a_module_file_has_every_part_and_leaves_nothing_behind() {
        let parts = Parts::unpacked(&file(&WHOLE), "a file").expect("the parts");
        let read = |path: PathBuf| std::fs::read(path).expect("a file");
        assert_eq!(read(parts.app.join("index.html")), b"<html>");
        assert_eq!(read(parts.module.join("paapeos_tv_bg.wasm")), b"\0asm");
        assert_eq!(read(parts.android.join("java/org/Main.java")), b"class");
        let root = parts.app.parent().expect("its directory").to_owned();
        assert!(!root.join("LICENSE").exists(), "only what a package needs");
        // Unpacked by hand, the directory is the same.
        assert_eq!(Parts::of(&root).expect("a directory").app, parts.app);
        drop(parts);
        assert!(!root.exists());
    }

    #[test]
    fn a_directory_of_wasm_bindgen_takes_the_rest_from_the_repository() {
        let directory = TempDir::new().expect("a directory");
        let parts = Parts::of(directory.path()).expect("the parts");
        assert_eq!(parts.module, directory.path());
        assert_eq!(parts.app, Path::new("crates/paapeos-tv/app"));
        assert_eq!(parts.android, Path::new("crates/paapeos-tv/android"));
    }

    #[test]
    fn what_is_no_module_file_is_refused_with_the_reason() {
        for (bytes, says) in [
            (b"not a zip".to_vec(), "is not a module file"),
            (file(&WHOLE[..3]), "it has no module/"),
            (file(&[("app/../../out", b"x")]), "unsafe name"),
        ] {
            let why = Parts::unpacked(&bytes, "a file").expect_err("refused");
            let why = why.to_string();
            assert!(why.starts_with("a file: ") && why.contains(says), "{why}");
        }
        let missing = Parts::of(Path::new("nowhere.zip")).expect_err("no file");
        assert!(missing.to_string().contains("nowhere.zip"));
    }

    /// A release on this computer: its files, by their path.
    async fn release(files: Vec<(String, Vec<u8>)>) -> String {
        let mut app = axum::Router::new();
        for (path, bytes) in files {
            app = app.route(&path, axum::routing::get(|| async move { bytes }));
        }
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a port");
        let address = listener.local_addr().expect("an address");
        tokio::spawn(async move { axum::serve(listener, app).await });
        format!("http://{address}")
    }

    #[tokio::test]
    async fn the_file_of_a_release_is_taken_only_when_the_release_is_signed() {
        let bytes = file(&WHOLE);
        let sum: String = Sha256::digest(&bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let sums = format!("{sum}  {}\n", name("1.2.3")).into_bytes();
        let (bundle, trust) = sign(&sums, &Signing::release("owner/repo", "1.2.3"));
        let source = |url, repository: &str| Source {
            url,
            repository: repository.to_owned(),
            trust: trust.clone(),
        };
        let files = |zip: &[u8]| {
            vec![
                ("/v1.2.3/SHA256SUMS".to_owned(), sums.clone()),
                (
                    "/v1.2.3/SHA256SUMS.sigstore.json".to_owned(),
                    bundle.clone(),
                ),
                (format!("/v1.2.3/{}", name("1.2.3")), zip.to_vec()),
            ]
        };
        let url = release(files(&bytes)).await;
        let taken = fetch(&source(url.clone(), "owner/repo"), "1.2.3").await;
        assert_eq!(taken.expect("the file"), bytes);

        // Another project's signature, another file, and no such release.
        let other = fetch(&source(url.clone(), "owner/fork"), "1.2.3").await;
        assert!(other.is_err());
        let changed = release(files(b"another file")).await;
        let why = fetch(&source(changed, "owner/repo"), "1.2.3")
            .await
            .expect_err("changed on the way");
        assert!(why.contains("does not match its checksum"), "{why}");
        let why = fetch(&source(url, "owner/repo"), "1.2.4")
            .await
            .expect_err("not released");
        assert!(why.contains("404"), "{why}");
    }
}
