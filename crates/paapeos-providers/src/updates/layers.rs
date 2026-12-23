//! The packages inside an image, read from its layers: the manifest for
//! the platform, then each gzip layer, in order, kept only for what matters
//! and its whiteouts. The system's packages come from `etc/os-release`,
//! `var/lib/dpkg/status`, `var/lib/dpkg/status.d/*` and
//! `lib/apk/db/installed`; the libraries of applications from Python's
//! `*.dist-info/METADATA`, the `package.json` of each package under
//! `node_modules` and the list of crates `cargo auditable` leaves inside an
//! executable. A Python or Node library that a package of the system owns is
//! left out: the system's advisories answer for it. Each layer is checked against its digest, nothing larger than
//! the limits is downloaded, and a file above its own limit is left out and
//! said so.

use super::oci::OciRegistry;
use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use paapeos_core::updates::packages::{
    parse_apk_installed, parse_dpkg_status, parse_os_release, Ecosystem, Package, PackageReport,
    FIELD_MAX, MAX_PACKAGES,
};
use paapeos_core::updates::{Coverage, ImageContents, ImageRef};
use serde_json::Value;
use sha1::Sha1;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::sync::Arc;

/// The largest package database file kept.
const FILE_MAX: u64 = 64 * 1024 * 1024;
/// The largest `METADATA` or `package.json` read.
const MANIFEST_MAX: u64 = 4 * 1024 * 1024;
/// The largest executable read for the crates it was built from.
const EXECUTABLE_MAX: u64 = 256 * 1024 * 1024;
/// The largest list of crates unpacked from one executable.
const AUDIT_MAX: usize = 8 * 1024 * 1024;
/// The most libraries kept from the files of one image, before those that
/// repeat are dropped.
const LIBRARIES_MAX: usize = 100_000;
/// The most layers read.
const LAYERS_MAX: usize = 128;

/// The reader of image layers.
pub struct LayerReader {
    registry: Arc<OciRegistry>,
    layer_max: u64,
    image_max: u64,
    platform: (String, String),
}

fn failed(reason: impl Into<String>) -> Coverage {
    Coverage::Failed {
        reason: reason.into().chars().take(300).collect(),
    }
}

/// What is kept of one file.
#[derive(Clone)]
enum Content {
    /// A file of a package database.
    Database(Vec<u8>),
    /// The libraries a file names.
    Libraries(Vec<Package>),
    /// The one a Python or Node package's own file is of, with the file's
    /// SHA-1, which `apk` keeps of what it installed.
    Library(Package, [u8; 20]),
    /// The mark of a Python library that `rpm` installed.
    OfRpm,
    /// A file that should have been read and was not, and why.
    Unread(&'static str),
}

/// The files that say something, as the layers leave them.
type Files = BTreeMap<String, Content>;

/// What a file may say, by its path and mode.
#[derive(Clone, Copy)]
enum Wanted {
    Database,
    Python,
    /// What installed a Python library, beside its `METADATA`.
    Installer,
    Node,
    /// An executable, which may list the crates it was built from.
    Executable,
}

/// Whether `dir` is where a package installed under `node_modules` begins:
/// what lies deeper in a package is its own business, and the
/// application's own manifest is not under `node_modules`.
fn node_package(dir: &str) -> bool {
    let mut parts = dir.rsplit('/');
    let (name, parent) = (parts.next(), parts.next());
    match parent {
        Some("node_modules") => name.is_some_and(|n| !n.starts_with('@')),
        Some(scope) => scope.starts_with('@') && parts.next() == Some("node_modules"),
        None => false,
    }
}

/// Where Debian and those built on it put the Python libraries their own
/// packages carry, and nothing else does. The distribution repairs them
/// without changing their version, so its advisories answer for them, by the
/// package, and `PyPI`'s would name what is already repaired.
const DEBIAN_PYTHON: &str = "usr/lib/python3/dist-packages/";

fn wanted(path: &str, mode: u32) -> Option<Wanted> {
    if matches!(
        path,
        "etc/os-release" | "usr/lib/os-release" | "var/lib/dpkg/status" | "lib/apk/db/installed"
    ) || path.starts_with("var/lib/dpkg/status.d/")
    {
        return Some(Wanted::Database);
    }
    let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
    if path.starts_with(DEBIAN_PYTHON) {
        None
    } else if name == "METADATA" && dir.ends_with(".dist-info") {
        Some(Wanted::Python)
    } else if name == "INSTALLER" && dir.ends_with(".dist-info") {
        Some(Wanted::Installer)
    } else if name == "package.json" && node_package(dir) {
        Some(Wanted::Node)
    } else if mode & 0o111 != 0 {
        Some(Wanted::Executable)
    } else {
        None
    }
}

/// A Python distribution's name as indexes and advisories compare it
/// (PEP 503): lower case, with `-`, `_` and `.` all one `-`.
pub(super) fn python_name(name: &str) -> String {
    name.to_ascii_lowercase()
        .split(['-', '_', '.'])
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

fn library(ecosystem: Ecosystem, name: &str, version: &str) -> Option<Package> {
    let (name, version) = (name.trim(), version.trim());
    let plain = |t: &str| !t.is_empty() && t.len() <= FIELD_MAX && !t.chars().any(char::is_control);
    (plain(name) && plain(version)).then(|| Package {
        name: name.to_string(),
        version: version.to_string(),
        source: None,
        ecosystem: Some(ecosystem),
    })
}

/// The distribution a `METADATA` file is of: its headers, which end at the
/// first empty line.
fn python_library(metadata: &[u8]) -> Option<Package> {
    let text = String::from_utf8_lossy(metadata);
    let header = |key: &str| {
        text.lines()
            .take_while(|line| !line.is_empty())
            .find_map(|line| line.strip_prefix(key))
    };
    library(
        Ecosystem::Python,
        &python_name(header("Name:")?),
        header("Version:")?,
    )
}

/// The package a `package.json` is of; one with no version is left out.
fn node_library(manifest: &[u8]) -> Option<Package> {
    let manifest = manifest.strip_prefix(b"\xef\xbb\xbf").unwrap_or(manifest);
    let manifest: Value = serde_json::from_slice(manifest).ok()?;
    library(
        Ecosystem::Node,
        manifest.get("name")?.as_str()?,
        manifest.get("version")?.as_str()?,
    )
}

/// The list `cargo auditable` puts in an executable.
#[derive(serde::Deserialize)]
struct Audit {
    packages: Vec<Crate>,
}

#[derive(serde::Deserialize)]
struct Crate {
    name: String,
    version: String,
    source: String,
    /// `build` for what only built it; left out for what is inside.
    #[serde(default)]
    kind: String,
    /// The program itself.
    #[serde(default)]
    root: bool,
}

/// The crates of crates.io inside an executable: a build tool is not in it,
/// and a crate from elsewhere is not the one an advisory names.
fn crates(list: &str) -> Vec<Package> {
    serde_json::from_str::<Audit>(list)
        .map(|audit| audit.packages)
        .unwrap_or_default()
        .iter()
        .filter(|c| c.source == "crates.io" && c.kind != "build" && !c.root)
        .filter_map(|c| library(Ecosystem::Rust, &c.name, &c.version))
        .collect()
}

/// What one regular file says, if anything.
///
/// # Errors
///
/// When it cannot be read, or a package database is too large.
fn read_file<R: Read>(
    entry: &mut tar::Entry<'_, R>,
    path: &str,
) -> Result<Option<Content>, String> {
    let Some(kind) = wanted(path, entry.header().mode().unwrap_or(0)) else {
        return Ok(None);
    };
    let size = entry.size();
    let mut bytes = Vec::new();
    let mut read = |bytes: &mut Vec<u8>, most: u64| {
        entry
            .by_ref()
            .take(most)
            .read_to_end(bytes)
            .map_err(|e| e.to_string())
    };
    let found = match kind {
        Wanted::Database => {
            if size > FILE_MAX {
                return Err(format!("{path} is too large"));
            }
            read(&mut bytes, FILE_MAX)?;
            return Ok(Some(Content::Database(bytes)));
        }
        Wanted::Python | Wanted::Node => {
            if size > MANIFEST_MAX {
                return Ok(Some(Content::Unread("over 4 MiB")));
            }
            read(&mut bytes, MANIFEST_MAX)?;
            let library = match kind {
                Wanted::Python => python_library(&bytes),
                _ => node_library(&bytes),
            };
            return Ok(library.map(|found| Content::Library(found, Sha1::digest(&bytes).into())));
        }
        Wanted::Installer => {
            read(&mut bytes, 16)?;
            return Ok((bytes.trim_ascii() == b"rpm").then_some(Content::OfRpm));
        }
        Wanted::Executable => {
            read(&mut bytes, 4)?;
            if bytes != b"\x7fELF" {
                return Ok(None);
            }
            if size > EXECUTABLE_MAX {
                return Ok(Some(Content::Unread("an executable over 256 MiB")));
            }
            read(&mut bytes, EXECUTABLE_MAX)?;
            match auditable_info::json_from_slice(&bytes, AUDIT_MAX) {
                Ok(list) => crates(&list),
                Err(auditable_info::Error::OutputLimitExceeded) => {
                    return Ok(Some(Content::Unread("its list of crates is over 8 MiB")));
                }
                // Built without `cargo auditable`, or not by Rust at all.
                Err(_) => Vec::new(),
            }
        }
    };
    Ok((!found.is_empty()).then_some(Content::Libraries(found)))
}

/// Reads one layer (a gzip tar) into `files`, applying its whiteouts.
///
/// # Errors
///
/// When it is not a gzip tar, or a package database is too large.
fn read_layer(layer: impl Read, files: &mut Files) -> Result<(), String> {
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(layer));
    let entries = archive.entries().map_err(|e| e.to_string())?;
    let clean =
        |path: &std::path::Path| path.to_string_lossy().trim_start_matches("./").to_string();
    // What this layer adds, kept apart until its end: its whiteouts hide
    // only what the layers below hold. `None` is a file that replaces one of
    // theirs and says nothing.
    let mut added: BTreeMap<String, Option<Content>> = BTreeMap::new();
    let count = |content: &Content| match content {
        Content::Libraries(found) => found.len(),
        Content::Library(..) => 1,
        _ => 0,
    };
    let mut libraries: usize = files.values().map(count).sum();
    for entry in entries {
        let mut entry = entry.map_err(|e| e.to_string())?;
        let path = clean(&entry.path().map_err(|e| e.to_string())?);
        let (dir, name) = path.rsplit_once('/').unwrap_or(("", path.as_str()));
        if name == ".wh..wh..opq" {
            let prefix = if dir.is_empty() {
                String::new()
            } else {
                format!("{dir}/")
            };
            files.retain(|key, _| !key.starts_with(&prefix));
            continue;
        }
        if let Some(gone) = name.strip_prefix(".wh.") {
            let gone = if dir.is_empty() {
                gone.to_string()
            } else {
                format!("{dir}/{gone}")
            };
            let prefix = format!("{gone}/");
            files.retain(|key, _| *key != gone && !key.starts_with(&prefix));
            continue;
        }
        let kind = entry.header().entry_type();
        if kind.is_dir() {
            continue;
        }
        // A file or a link where a directory was: what it held is gone.
        let under = format!("{path}/");
        let below = |(key, _): &(&String, &Content)| key.starts_with(&under);
        let held = files.range(under.clone()..).take_while(below);
        for key in held.map(|(key, _)| key.clone()).collect::<Vec<_>>() {
            files.remove(&key);
        }
        let mut content = if kind.is_file() {
            read_file(&mut entry, &path)?
        } else if kind.is_hard_link() {
            // The same file as one seen before, or as one that was passed
            // over (a package store's), which is then said.
            let mode = entry.header().mode().unwrap_or(0);
            let target = entry.link_name().map_err(|e| e.to_string())?;
            let target = target.map(|t| clean(&t)).unwrap_or_default();
            added
                .get(&target)
                .cloned()
                .flatten()
                .or_else(|| files.get(&target).cloned())
                .or_else(|| {
                    let manifest = matches!(
                        wanted(&path, mode),
                        Some(Wanted::Python | Wanted::Node | Wanted::Database)
                    );
                    (manifest && wanted(&target, mode).is_none())
                        .then_some(Content::Unread("a hard link to a file not read"))
                })
        } else {
            None
        };
        libraries += content.as_ref().map_or(0, count);
        if libraries > LIBRARIES_MAX {
            content = content.map(|c| match c {
                Content::Libraries(_) | Content::Library(..) => {
                    Content::Unread("more libraries than are kept")
                }
                other => other,
            });
        }
        if content.is_some() || files.contains_key(&path) || added.contains_key(&path) {
            added.insert(path, content);
        }
    }
    for (path, content) in added {
        match content {
            Some(content) => files.insert(path, content),
            None => files.remove(&path),
        };
    }
    Ok(())
}

/// The files of `files` that packages of the system own: of a Python or Node
/// library, and still as the package manager left them. One that `pip` or
/// `npm` replaced in its place since is the application's. Judged once every
/// layer was read, since the database is whole in the last that has it.
fn owned<'a>(files: &'a Files, apk: Option<&str>) -> BTreeSet<&'a str> {
    let mut owned: BTreeSet<&str> = files
        .iter()
        .filter(|(_, content)| matches!(content, Content::OfRpm))
        .filter_map(|(path, _)| {
            let metadata = format!("{}METADATA", path.strip_suffix("INSTALLER")?);
            files.get_key_value(&metadata)
        })
        .map(|(path, _)| path.as_str())
        .collect();
    // `F:` a directory, `R:` a file in it, `Z:` that file's checksum.
    let (mut dir, mut file) = ("", None);
    for line in apk.unwrap_or_default().lines() {
        match line.split_at_checked(2) {
            Some(("F:", value)) => (dir, file) = (value, None),
            Some(("R:", value)) => {
                file = files.get_key_value(format!("{dir}/{value}").as_str());
            }
            Some(("Z:", value)) => {
                if let Some((path, Content::Library(_, sum))) = file {
                    let kept = value.strip_prefix("Q1").map(|sum| STANDARD.decode(sum));
                    if kept.is_some_and(|kept| kept.is_ok_and(|kept| kept == sum)) {
                        owned.insert(path);
                    }
                }
            }
            _ => {}
        }
    }
    owned
}

/// The packages the files say, or why they cannot be told: the system's
/// first, then the libraries.
///
/// # Errors
///
/// A [`Coverage`] when no database and no library this reader knows is
/// there.
fn report_of(files: &Files) -> Result<PackageReport, Coverage> {
    let text = |key: &str| match files.get(key) {
        Some(Content::Database(bytes)) => Some(String::from_utf8_lossy(bytes).to_string()),
        _ => None,
    };
    let release = text("etc/os-release").or_else(|| text("usr/lib/os-release"));
    let mut dpkg: Vec<_> = text("var/lib/dpkg/status")
        .map(|t| parse_dpkg_status(&t))
        .unwrap_or_default();
    let apk = text("lib/apk/db/installed");
    let owned = owned(files, apk.as_deref());
    let mut libraries = Vec::new();
    let mut unread = Vec::new();
    for (path, content) in files {
        match content {
            Content::Database(bytes) if path.starts_with("var/lib/dpkg/status.d/") => {
                dpkg.extend(parse_dpkg_status(&String::from_utf8_lossy(bytes)));
            }
            Content::Database(_) | Content::OfRpm => {}
            Content::Library(..) if owned.contains(path.as_str()) => {}
            Content::Library(found, _) => libraries.push(found.clone()),
            Content::Libraries(found) => libraries.extend(found.iter().cloned()),
            Content::Unread(why) => unread.push((path, why)),
        }
    }
    let system = if dpkg.is_empty() {
        apk.map(|t| ("apk", parse_apk_installed(&t)))
    } else {
        Some(("dpkg", dpkg))
    };
    let mut lacks = Vec::new();
    // A system that says what it is and keeps its packages some other way.
    if system.is_none() && release.is_some() {
        lacks.push("the system's packages were not read (no dpkg or apk database)".to_string());
    }
    if let Some((path, why)) = unread.first() {
        let path: String = path.chars().filter(|c| !c.is_control()).take(80).collect();
        lacks.push(format!(
            "{} file(s) not read, such as {path} ({why})",
            unread.len()
        ));
    }
    if system.is_none() && libraries.is_empty() {
        let mut reason = "no package database and no Python, Node or Rust library this build \
                          reads (a static or distroless-static image?)"
            .to_string();
        if !unread.is_empty() {
            reason = format!("{reason}; {}", lacks.join("; "));
        }
        return Err(Coverage::Unsupported { reason });
    }
    let (format, mut packages) = system.unwrap_or_default();
    packages.sort();
    packages.dedup();
    libraries.sort();
    libraries.dedup();
    packages.append(&mut libraries);
    if packages.len() > MAX_PACKAGES {
        packages.truncate(MAX_PACKAGES);
        lacks.push(format!("more than {MAX_PACKAGES} packages"));
    }
    Ok(PackageReport {
        os: release.map(|t| parse_os_release(&t)).unwrap_or_default(),
        format: format.to_string(),
        packages,
        pending: Vec::new(),
        reboot_required: false,
        at: 0,
        lists_refreshed_at: 0,
        can_apply: false,
        pending_unknown: false,
        unread: (!lacks.is_empty()).then(|| lacks.join("; ").chars().take(FIELD_MAX).collect()),
    })
}

impl LayerReader {
    /// A reader through `registry`, with the limits in MiB.
    #[must_use]
    pub fn new(registry: Arc<OciRegistry>, layer_mib: u64, image_mib: u64) -> LayerReader {
        LayerReader {
            registry,
            layer_max: layer_mib.saturating_mul(1024 * 1024),
            image_max: image_mib.saturating_mul(1024 * 1024),
            platform: ("linux".to_string(), "amd64".to_string()),
        }
    }

    /// Reads images for this platform (`linux`, `arm64`) instead of
    /// `linux/amd64`.
    #[must_use]
    pub fn for_platform(mut self, os: &str, architecture: &str) -> LayerReader {
        self.platform = (os.to_string(), architecture.to_string());
        self
    }

    /// The image manifest for the platform, from an index or as it is.
    async fn manifest(&self, image: &ImageRef, digest: &str) -> Result<Value, Coverage> {
        let (manifest, _) = self
            .registry
            .manifest(image, digest)
            .await
            .map_err(|e| failed(e.to_string()))?;
        let Some(list) = manifest.get("manifests").and_then(Value::as_array) else {
            return Ok(manifest);
        };
        let chosen = list
            .iter()
            .find(|m| {
                m.pointer("/platform/os").and_then(Value::as_str) == Some(&self.platform.0)
                    && m.pointer("/platform/architecture").and_then(Value::as_str)
                        == Some(&self.platform.1)
            })
            .or_else(|| {
                list.iter()
                    .find(|m| m.pointer("/platform/os").and_then(Value::as_str) == Some("linux"))
            })
            .and_then(|m| m.get("digest").and_then(Value::as_str))
            .ok_or_else(|| Coverage::Unsupported {
                reason: "no image for a platform this build reads".to_string(),
            })?;
        self.registry
            .manifest(image, chosen)
            .await
            .map(|(m, _)| m)
            .map_err(|e| failed(e.to_string()))
    }

    /// Downloads one layer to a file, checking its size and digest.
    async fn download(
        &self,
        image: &ImageRef,
        digest: &str,
        path: &std::path::Path,
    ) -> Result<(), Coverage> {
        use tokio::io::AsyncWriteExt;
        let mut response = self
            .registry
            .blob(image, digest)
            .await
            .map_err(|e| failed(e.to_string()))?;
        let mut file = tokio::fs::File::create(path)
            .await
            .map_err(|e| failed(format!("a temporary file: {e}")))?;
        let mut hasher = Sha256::new();
        let mut size: u64 = 0;
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|e| failed(format!("a layer: {e}")))?
        {
            size += chunk.len() as u64;
            if size > self.layer_max {
                return Err(Coverage::TooLarge);
            }
            hasher.update(&chunk);
            file.write_all(&chunk)
                .await
                .map_err(|e| failed(format!("a temporary file: {e}")))?;
        }
        file.flush()
            .await
            .map_err(|e| failed(format!("a temporary file: {e}")))?;
        if format!("sha256:{}", super::oci::hex(&hasher.finalize())) != digest {
            return Err(failed("a layer does not match its digest"));
        }
        Ok(())
    }
}

#[paapeos_core::async_trait]
impl ImageContents for LayerReader {
    async fn packages(&self, image: &ImageRef, digest: &str) -> Result<PackageReport, Coverage> {
        let manifest = self.manifest(image, digest).await?;
        let layers = manifest
            .get("layers")
            .and_then(Value::as_array)
            .ok_or_else(|| failed("a manifest with no layers"))?;
        if layers.len() > LAYERS_MAX {
            return Err(Coverage::TooLarge);
        }
        let mut total: u64 = 0;
        for layer in layers {
            let size = layer.get("size").and_then(Value::as_u64).unwrap_or(0);
            if size > self.layer_max {
                return Err(Coverage::TooLarge);
            }
            total += size;
            let media = layer.get("mediaType").and_then(Value::as_str).unwrap_or("");
            if !(media.ends_with("tar+gzip") || media.ends_with("tar.gzip")) {
                return Err(Coverage::Unsupported {
                    reason: format!("a layer of type {media}, which this build does not read"),
                });
            }
        }
        if total > self.image_max {
            return Err(Coverage::TooLarge);
        }
        let dir = std::env::temp_dir().join(format!(
            "paapeos-layers-{}-{}",
            std::process::id(),
            &digest.trim_start_matches("sha256:")[..12.min(digest.len().saturating_sub(7))]
        ));
        tokio::fs::create_dir_all(&dir)
            .await
            .map_err(|e| failed(format!("a temporary directory: {e}")))?;
        let result = async {
            let mut files = Files::new();
            for (index, layer) in layers.iter().enumerate() {
                let layer_digest = layer
                    .get("digest")
                    .and_then(Value::as_str)
                    .filter(|d| paapeos_core::updates::is_digest(d))
                    .ok_or_else(|| failed("a layer with no digest"))?;
                let path = dir.join(format!("layer-{index}"));
                self.download(image, layer_digest, &path).await?;
                let mut taken = std::mem::take(&mut files);
                let path_for_read = path.clone();
                taken = tokio::task::spawn_blocking(move || {
                    let file = std::fs::File::open(&path_for_read).map_err(|e| e.to_string())?;
                    read_layer(std::io::BufReader::new(file), &mut taken).map(|()| taken)
                })
                .await
                .map_err(|e| failed(e.to_string()))?
                .map_err(|e| failed(format!("a layer: {e}")))?;
                files = taken;
                let _ = tokio::fs::remove_file(&path).await;
            }
            report_of(&files)
        }
        .await;
        let _ = tokio::fs::remove_dir_all(&dir).await;
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A gzip tar of `files` (path, content); an ELF file is executable.
    pub(crate) fn layer(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
            Vec::new(),
            flate2::Compression::fast(),
        ));
        for (path, content) in files {
            let mut header = tar::Header::new_gnu();
            header.set_size(content.len() as u64);
            header.set_mode(if content.starts_with(b"\x7fELF") {
                0o755
            } else {
                0o644
            });
            header.set_cksum();
            builder.append_data(&mut header, path, *content).unwrap();
        }
        builder.into_inner().unwrap().finish().unwrap()
    }

    #[test]
    fn layers_are_read_in_order_with_their_whiteouts() {
        let mut files = Files::new();
        read_layer(
            &layer(&[
                ("etc/os-release", b"ID=debian\nVERSION_ID=\"12\"\n"),
                (
                    "var/lib/dpkg/status",
                    b"Package: libssl3\nStatus: install ok installed\nSource: openssl\nVersion: 3.0.11-1\n",
                ),
                ("usr/bin/tool", b"not kept"),
            ])[..],
            &mut files,
        )
        .unwrap();
        assert_eq!(files.len(), 2);
        let report = report_of(&files).unwrap();
        assert_eq!(report.os.id, "debian");
        assert_eq!(report.packages[0].source.as_deref(), Some("openssl"));
        // A later layer removes the database: nothing is known.
        read_layer(&layer(&[("var/lib/dpkg/.wh.status", b"")])[..], &mut files).unwrap();
        assert!(matches!(
            report_of(&files),
            Err(Coverage::Unsupported { .. })
        ));
    }

    #[test]
    fn alpine_and_distroless_are_read() {
        let mut files = Files::new();
        read_layer(
            &layer(&[
                ("etc/os-release", b"ID=alpine\nVERSION_ID=3.19.1\n"),
                ("lib/apk/db/installed", b"P:musl\nV:1.2.4-r2\n"),
            ])[..],
            &mut files,
        )
        .unwrap();
        assert_eq!(report_of(&files).unwrap().format, "apk");
        let mut distroless = Files::new();
        read_layer(
            &layer(&[(
                "var/lib/dpkg/status.d/base",
                b"Package: base-files\nVersion: 12.4\n",
            )])[..],
            &mut distroless,
        )
        .unwrap();
        assert_eq!(report_of(&distroless).unwrap().packages.len(), 1);
    }

    /// A 64-bit ELF executable whose `.dep-v0` section holds `list`, as
    /// `cargo auditable` leaves it: zlib-compressed JSON.
    fn auditable(list: &str) -> Vec<u8> {
        use std::io::Write;
        let mut zlib = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        zlib.write_all(list.as_bytes()).unwrap();
        let data = zlib.finish().unwrap();
        let names = b"\0.dep-v0\0.shstrtab\0";
        let (data_at, names_at) = (64, 64 + data.len());
        let mut elf = vec![0_u8; 64];
        elf[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        // Where the section headers are, their size and number, and which
        // one names them.
        elf[40..48].copy_from_slice(&((names_at + names.len()) as u64).to_le_bytes());
        elf[58..60].copy_from_slice(&64_u16.to_le_bytes());
        elf[60..62].copy_from_slice(&3_u16.to_le_bytes());
        elf[62..64].copy_from_slice(&2_u16.to_le_bytes());
        elf.extend_from_slice(&data);
        elf.extend_from_slice(names);
        for (name, at, size) in [
            (0_u32, 0, 0),
            (1, data_at, data.len()),
            (9, names_at, names.len()),
        ] {
            let mut header = [0_u8; 64];
            header[..4].copy_from_slice(&name.to_le_bytes());
            header[24..32].copy_from_slice(&(at as u64).to_le_bytes());
            header[32..40].copy_from_slice(&(size as u64).to_le_bytes());
            elf.extend_from_slice(&header);
        }
        elf
    }

    fn libraries(files: &Files) -> Vec<(Ecosystem, String, String)> {
        report_of(files)
            .unwrap()
            .packages
            .into_iter()
            .filter_map(|p| Some((p.ecosystem?, p.name, p.version)))
            .collect()
    }

    const CRATES: &str = r#"{"packages":[
        {"name":"cc","version":"1.0.0","source":"crates.io","kind":"build"},
        {"name":"mine","version":"0.1.0","source":"local","root":true},
        {"name":"forked","version":"0.2.0","source":"git"},
        {"name":"time","version":"0.1.45","source":"crates.io","dependencies":[0]}]}"#;

    #[test]
    fn python_node_and_rust_libraries_are_found() {
        let mut files = Files::new();
        let program = auditable(CRATES);
        read_layer(
            &layer(&[
                (
                    "usr/lib/python3/site-packages/Django_X-4.2.dist-info/METADATA",
                    b"Metadata-Version: 2.1\r\nName: Django_X\r\nVersion: 4.2\r\n\r\nName: not this\r\n",
                ),
                (
                    "app/node_modules/express/package.json",
                    br#"{"name":"express","version":"4.18.0"}"#,
                ),
                (
                    "app/node_modules/express/node_modules/@babel/core/package.json",
                    b"\xef\xbb\xbf{\"name\":\"@babel/core\",\"version\":\"7.0.0\"}",
                ),
                (
                    "app/node_modules/express/test/package.json",
                    br#"{"name":"fixture","version":"1.0.0"}"#,
                ),
                (
                    "app/node_modules/untold/package.json",
                    br#"{"name":"untold"}"#,
                ),
                ("app/package.json", br#"{"name":"the-app","version":"1.0.0"}"#),
                ("usr/local/bin/server", &program),
                ("usr/local/bin/script", b"#!/bin/sh\n"),
                // Debian's own, which its advisories answer for.
                (
                    "usr/lib/python3/dist-packages/urllib3-1.26.12.dist-info/METADATA",
                    b"Name: urllib3\nVersion: 1.26.12\n",
                ),
            ])[..],
            &mut files,
        )
        .unwrap();
        let found = |e, n: &str, v: &str| (e, n.to_string(), v.to_string());
        assert_eq!(
            libraries(&files),
            [
                found(Ecosystem::Node, "@babel/core", "7.0.0"),
                found(Ecosystem::Python, "django-x", "4.2"),
                found(Ecosystem::Node, "express", "4.18.0"),
                found(Ecosystem::Rust, "time", "0.1.45"),
            ]
        );
        // No system at all: what there is was read.
        assert_eq!(report_of(&files).unwrap().unread, None);
    }

    /// What `apk` writes of `package`, which has the file `name` with
    /// `content` in `dir`.
    fn apk_package(package: &str, dir: &str, name: &str, content: &[u8]) -> String {
        let sum = STANDARD.encode(Sha1::digest(content));
        format!(
            "P:{package}\nV:1-r0\nF:usr\nF:{dir}\nR:__init__.py\nZ:Q1AAAA\nR:{name}\na:0:0:644\nZ:Q1{sum}\n\n"
        )
    }

    #[test]
    fn what_a_package_of_alpine_owns_is_the_systems() {
        let site = "usr/lib/python3.12/site-packages";
        let of = |name: &str, version: &str| {
            (
                format!("{site}/{name}-{version}.dist-info"),
                format!("Name: {name}\nVersion: {version}\n"),
            )
        };
        let (urllib3, flask) = (of("urllib3", "1.26.12"), of("flask", "2.0.0"));
        let npm = br#"{"name":"npm","version":"10.0.0"}"#;
        let npm_dir = "usr/lib/node_modules/npm";
        let database = [
            apk_package("py3-urllib3", &urllib3.0, "METADATA", urllib3.1.as_bytes()),
            apk_package("npm", npm_dir, "package.json", npm),
        ]
        .concat();
        let mut files = Files::new();
        read_layer(
            &layer(&[
                ("etc/os-release", b"ID=alpine\nVERSION_ID=3.23.0\n"),
                (&format!("{}/METADATA", urllib3.0), urllib3.1.as_bytes()),
                (&format!("{npm_dir}/package.json"), npm),
                ("lib/apk/db/installed", database.as_bytes()),
            ])[..],
            &mut files,
        )
        .unwrap();
        assert_eq!(libraries(&files), []);
        // Beside it, what `pip` brought; and the system's own replaced, one
        // by another version, one in the very same place.
        let newer = of("urllib3", "2.0.0");
        read_layer(
            &layer(&[
                (&format!("{}/METADATA", flask.0), flask.1.as_bytes()),
                (&format!("{site}/.wh.urllib3-1.26.12.dist-info"), b""),
                (&format!("{}/METADATA", newer.0), newer.1.as_bytes()),
                (
                    &format!("{npm_dir}/package.json"),
                    br#"{"name":"npm","version":"11.0.0"}"#,
                ),
            ])[..],
            &mut files,
        )
        .unwrap();
        let found = |e, n: &str, v: &str| (e, n.to_string(), v.to_string());
        assert_eq!(
            libraries(&files),
            [
                found(Ecosystem::Python, "flask", "2.0.0"),
                found(Ecosystem::Node, "npm", "11.0.0"),
                found(Ecosystem::Python, "urllib3", "2.0.0"),
            ]
        );
    }

    #[test]
    fn a_python_library_that_rpm_installed_is_the_systems() {
        let dir = "usr/lib/python3.9/site-packages/urllib3-1.26.5.dist-info";
        let metadata = b"Name: urllib3\nVersion: 1.26.5\n";
        let (metadata_at, installer) = (format!("{dir}/METADATA"), format!("{dir}/INSTALLER"));
        let mut files = Files::new();
        read_layer(
            &layer(&[
                ("etc/os-release", b"ID=rocky\nVERSION_ID=9.6\n"),
                (&metadata_at, metadata),
                (&installer, b"rpm\n"),
                (
                    "usr/local/lib/python3.9/site-packages/flask-2.0.0.dist-info/METADATA",
                    b"Name: flask\nVersion: 2.0.0\n",
                ),
                (
                    "usr/local/lib/python3.9/site-packages/flask-2.0.0.dist-info/INSTALLER",
                    b"pip\n",
                ),
            ])[..],
            &mut files,
        )
        .unwrap();
        let flask = (Ecosystem::Python, "flask".to_string(), "2.0.0".to_string());
        assert_eq!(libraries(&files), [flask]);
        // Written again by `pip`, it is the application's.
        read_layer(
            &layer(&[(&metadata_at, metadata), (&installer, b"pip\n")])[..],
            &mut files,
        )
        .unwrap();
        assert_eq!(libraries(&files).len(), 2);
    }

    #[test]
    fn what_a_later_layer_removes_or_replaces_is_gone() {
        let mut files = Files::new();
        let program = auditable(CRATES);
        let package = br#"{"name":"left-pad","version":"1.0.0"}"#;
        read_layer(
            &layer(&[
                ("a/node_modules/left-pad/package.json", package),
                ("b/x.dist-info/METADATA", b"Name: x\nVersion: 1\n"),
                ("opt/node_modules/left-pad/package.json", package),
                (
                    "srv/node_modules/right-pad/package.json",
                    br#"{"name":"right-pad","version":"1.0.0"}"#,
                ),
                ("usr/bin/server", &program),
            ])[..],
            &mut files,
        )
        .unwrap();
        assert_eq!(libraries(&files).len(), 4);
        read_layer(
            &layer(&[
                ("a/node_modules/.wh.left-pad", b""),
                // What the layer itself adds beside its whiteout stays.
                ("b/y.dist-info/METADATA", b"Name: y\nVersion: 2\n"),
                ("b/.wh..wh..opq", b""),
                ("opt/.wh.node_modules", b""),
                // A file where a directory was.
                ("srv/node_modules", b""),
                // Rebuilt without the list.
                ("usr/bin/server", b"\x7fELF and no more"),
            ])[..],
            &mut files,
        )
        .unwrap();
        assert_eq!(
            libraries(&files),
            [(Ecosystem::Python, "y".to_string(), "2".to_string())]
        );
    }

    #[test]
    fn a_huge_file_is_left_out_and_said() {
        let mut files = Files::new();
        let huge = vec![b' '; usize::try_from(MANIFEST_MAX).unwrap() + 1];
        read_layer(
            &layer(&[
                ("etc/os-release", b"ID=fedora\nVERSION_ID=40\n"),
                ("app/node_modules/big/package.json", &huge),
                (
                    "app/node_modules/small/package.json",
                    br#"{"name":"small","version":"1.0.0"}"#,
                ),
            ])[..],
            &mut files,
        )
        .unwrap();
        let report = report_of(&files).unwrap();
        assert_eq!(report.packages.len(), 1);
        let unread = report.unread.unwrap();
        assert!(unread.contains("no dpkg or apk database"), "{unread}");
        assert!(unread.contains("big/package.json (over 4 MiB)"), "{unread}");
        // Removed by a later layer, it is no longer missed.
        read_layer(&layer(&[("app/node_modules/.wh.big", b"")])[..], &mut files).unwrap();
        let unread = report_of(&files).unwrap().unread.unwrap();
        assert!(!unread.contains("big"), "{unread}");
    }
}
