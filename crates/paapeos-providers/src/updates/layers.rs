//! The packages inside an image, read from its layers: the manifest for
//! the platform, then each gzip layer, in order, kept only for the files
//! that matter (`etc/os-release`, `var/lib/dpkg/status`,
//! `var/lib/dpkg/status.d/*`, `lib/apk/db/installed`) and their whiteouts.
//! Each layer is checked against its digest, and nothing larger than the
//! limits is downloaded.

use super::oci::OciRegistry;
use paapeos_core::updates::packages::{
    parse_apk_installed, parse_dpkg_status, parse_os_release, PackageReport,
};
use paapeos_core::updates::{Coverage, ImageContents, ImageRef};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::Read;
use std::sync::Arc;

/// The largest package database file kept.
const FILE_MAX: u64 = 64 * 1024 * 1024;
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

/// The files of the databases, as each layer leaves them: `None` is a
/// whiteout.
type Files = BTreeMap<String, Option<Vec<u8>>>;

fn wanted(path: &str) -> bool {
    matches!(
        path,
        "etc/os-release" | "usr/lib/os-release" | "var/lib/dpkg/status" | "lib/apk/db/installed"
    ) || path.starts_with("var/lib/dpkg/status.d/")
}

/// Reads one layer (a gzip tar) into `files`, applying its whiteouts.
///
/// # Errors
///
/// When it is not a gzip tar.
pub fn read_layer(layer: impl Read, files: &mut Files) -> Result<(), String> {
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(layer));
    let entries = archive.entries().map_err(|e| e.to_string())?;
    for entry in entries {
        let mut entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path().map_err(|e| e.to_string())?;
        let path = path.to_string_lossy().trim_start_matches("./").to_string();
        let (dir, name) = path.rsplit_once('/').unwrap_or(("", path.as_str()));
        if name == ".wh..wh..opq" {
            let prefix = format!("{dir}/");
            for (key, value) in files.iter_mut() {
                if key.starts_with(&prefix) {
                    *value = None;
                }
            }
            continue;
        }
        if let Some(gone) = name.strip_prefix(".wh.") {
            let gone = if dir.is_empty() {
                gone.to_string()
            } else {
                format!("{dir}/{gone}")
            };
            let prefix = format!("{gone}/");
            for (key, value) in files.iter_mut() {
                if *key == gone || key.starts_with(&prefix) {
                    *value = None;
                }
            }
            continue;
        }
        if !wanted(&path) || !entry.header().entry_type().is_file() {
            continue;
        }
        if entry.size() > FILE_MAX {
            return Err(format!("{path} is too large"));
        }
        let mut bytes = Vec::new();
        entry
            .by_ref()
            .take(FILE_MAX)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        files.insert(path, Some(bytes));
    }
    Ok(())
}

/// The packages the files say, or why they cannot be told.
///
/// # Errors
///
/// A [`Coverage`] when no database this reader knows is there.
pub fn report_of(files: &Files) -> Result<PackageReport, Coverage> {
    let text = |key: &str| {
        files
            .get(key)
            .and_then(Option::as_ref)
            .map(|b| String::from_utf8_lossy(b).to_string())
    };
    let os = text("etc/os-release")
        .or_else(|| text("usr/lib/os-release"))
        .map(|t| parse_os_release(&t))
        .unwrap_or_default();
    let mut dpkg: Vec<_> = text("var/lib/dpkg/status")
        .map(|t| parse_dpkg_status(&t))
        .unwrap_or_default();
    for (key, value) in files {
        if key.starts_with("var/lib/dpkg/status.d/") {
            if let Some(bytes) = value {
                dpkg.extend(parse_dpkg_status(&String::from_utf8_lossy(bytes)));
            }
        }
    }
    let (format, packages) = if !dpkg.is_empty() {
        ("dpkg", dpkg)
    } else if let Some(apk) = text("lib/apk/db/installed") {
        ("apk", parse_apk_installed(&apk))
    } else {
        return Err(Coverage::Unsupported {
            reason: "no package database this build reads (a static or distroless-static image?)"
                .to_string(),
        });
    };
    let mut packages = packages;
    packages.sort();
    packages.dedup();
    Ok(PackageReport {
        os,
        format: format.to_string(),
        packages,
        pending: Vec::new(),
        reboot_required: false,
        at: 0,
        lists_refreshed_at: 0,
        can_apply: false,
        pending_unknown: false,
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

    /// A gzip tar of `files` (path, content).
    pub(crate) fn layer(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
            Vec::new(),
            flate2::Compression::fast(),
        ));
        for (path, content) in files {
            let mut header = tar::Header::new_gnu();
            header.set_size(content.len() as u64);
            header.set_mode(0o644);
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
}
