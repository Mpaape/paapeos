//! What an image of a registry is made of.

use super::AT_ONCE;
use crate::oci::OciRegistry;
use futures::{StreamExt, TryStreamExt};
use oci_spec::image::{Descriptor, ImageIndex, ImageManifest, Platform};
use paapeos_core::packages::{Contents, PackageRef, Part, PartRole, Sum};
use paapeos_core::ports::{ProviderError, ProviderResult};
use paapeos_core::updates::ImageRef;
use serde::Deserialize;

/// Most descriptions one image has: a platform each, and what refers to it.
const DESCRIPTIONS_MAX: usize = 200;

/// A manifest of a registry: of one platform, or the list of several.
#[derive(Deserialize)]
#[serde(untagged)]
enum Manifest {
    Index(ImageIndex),
    Image(ImageManifest),
}

fn invalid(what: impl std::fmt::Display) -> ProviderError {
    ProviderError::Invalid(format!("registry: {what}"))
}

fn sum(digest: &str) -> ProviderResult<Sum> {
    digest
        .parse()
        .map_err(|error| invalid(format!("a digest: {error}")))
}

fn part(role: PartRole, of: &Descriptor) -> ProviderResult<Part> {
    Ok(Part {
        role,
        sum: Some(sum(of.digest().as_ref())?),
        size: Some(of.size()),
        media_type: Some(of.media_type().to_string()),
        file: None,
    })
}

/// `linux/arm64/v8`; `None` for what is for no platform, as the notes a
/// builder leaves beside an image.
fn platform(of: &Platform) -> Option<String> {
    let (os, architecture) = (of.os().to_string(), of.architecture().to_string());
    if os == "unknown" || os.is_empty() {
        return None;
    }
    Some(match of.variant() {
        Some(variant) => format!("{os}/{architecture}/{variant}"),
        None => format!("{os}/{architecture}"),
    })
}

/// The configuration and the layers `manifest` names.
fn blobs(manifest: &ImageManifest) -> ProviderResult<Vec<Part>> {
    std::iter::once(manifest.config())
        .chain(manifest.layers())
        .map(|blob| part(PartRole::Blob, blob))
        .collect()
}

/// What `package`, an image `registry` keeps as `host`, is made of: a request
/// for its description, and one more for each platform when it has several.
pub(crate) async fn contents(
    registry: &OciRegistry,
    host: &str,
    package: &PackageRef,
) -> ProviderResult<Contents> {
    let image = ImageRef {
        registry: host.to_string(),
        repository: package.name().to_string(),
        tag: None,
        digest: None,
    };
    let (body, digest) = registry.manifest_bytes(&image, package.version()).await?;
    let read = |body: &[u8]| -> ProviderResult<Manifest> {
        serde_json::from_slice(body).map_err(|_| invalid("a description this build does not read"))
    };
    let root = |media_type: Option<String>| -> ProviderResult<Part> {
        Ok(Part {
            role: PartRole::Root,
            sum: Some(sum(&digest)?),
            size: Some(body.len() as u64),
            media_type,
            file: None,
        })
    };
    match read(&body)? {
        Manifest::Image(manifest) => {
            let mut parts = blobs(&manifest)?;
            parts.push(root(
                manifest.media_type().as_ref().map(ToString::to_string),
            )?);
            Ok(Contents {
                parts,
                platforms: Vec::new(),
            })
        }
        Manifest::Index(index) => {
            let named = index.manifests();
            if named.len() > DESCRIPTIONS_MAX {
                return Err(invalid("an image of more platforms than this build reads"));
            }
            let each = named.iter().map(|one| async {
                let (body, _) = registry
                    .manifest_bytes(&image, one.digest().as_ref())
                    .await?;
                match read(&body)? {
                    Manifest::Image(manifest) => {
                        let mut parts = blobs(&manifest)?;
                        parts.push(part(PartRole::Manifest, one)?);
                        Ok(parts)
                    }
                    Manifest::Index(_) => Err(invalid("a list of images inside another")),
                }
            });
            // In the order of the list, so that two readings of one image are
            // the same.
            let each: Vec<Vec<Part>> = futures::stream::iter(each)
                .buffered(AT_ONCE)
                .try_collect()
                .await?;
            let mut parts: Vec<Part> = each.into_iter().flatten().collect();
            parts.push(root(index.media_type().as_ref().map(ToString::to_string))?);
            let platforms = named.iter().filter_map(|one| one.platform().as_ref());
            Ok(Contents {
                parts,
                platforms: platforms.filter_map(platform).collect(),
            })
        }
    }
}
