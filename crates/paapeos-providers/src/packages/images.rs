//! What an image of a registry is made of.

use super::AT_ONCE;
use crate::oci::OciRegistry;
use futures::{StreamExt, TryStreamExt};
use paapeos_core::packages::{Contents, PackageRef, Part, PartRole, Sum};
use paapeos_core::ports::{ProviderError, ProviderResult};
use paapeos_core::updates::ImageRef;
use serde::Deserialize;

/// Most descriptions one image has: a platform each, and what refers to it.
const DESCRIPTIONS_MAX: usize = 200;

/// A manifest of a registry: of one platform, or the list of several. The
/// fields that are read, which OCI and Docker write alike.
#[derive(Deserialize)]
#[serde(untagged)]
enum Manifest {
    Index {
        #[serde(rename = "mediaType")]
        media_type: Option<String>,
        manifests: Vec<Descriptor>,
    },
    Image {
        #[serde(rename = "mediaType")]
        media_type: Option<String>,
        config: Descriptor,
        layers: Vec<Descriptor>,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Descriptor {
    media_type: Option<String>,
    digest: Sum,
    size: u64,
    platform: Option<Platform>,
}

#[derive(Deserialize)]
struct Platform {
    #[serde(default)]
    os: String,
    #[serde(default)]
    architecture: String,
    variant: Option<String>,
}

fn invalid(what: impl std::fmt::Display) -> ProviderError {
    ProviderError::Invalid(format!("registry: {what}"))
}

fn part(role: PartRole, of: &Descriptor) -> Part {
    Part {
        role,
        sum: Some(of.digest.clone()),
        size: Some(of.size),
        media_type: of.media_type.clone(),
        file: None,
    }
}

/// `linux/arm64/v8`; `None` for what is for no platform, as the notes a
/// builder leaves beside an image.
fn platform(of: &Platform) -> Option<String> {
    let Platform {
        os, architecture, ..
    } = of;
    if os.is_empty() || os == "unknown" {
        return None;
    }
    Some(match &of.variant {
        Some(variant) => format!("{os}/{architecture}/{variant}"),
        None => format!("{os}/{architecture}"),
    })
}

/// The configuration and the layers of one platform.
fn blobs(config: &Descriptor, layers: &[Descriptor]) -> Vec<Part> {
    std::iter::once(config)
        .chain(layers)
        .map(|blob| part(PartRole::Blob, blob))
        .collect()
}

fn read(body: &[u8]) -> ProviderResult<Manifest> {
    serde_json::from_slice(body).map_err(|_| invalid("a description this build does not read"))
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
    let (mut contents, media_type) = match read(&body)? {
        Manifest::Image {
            media_type,
            config,
            layers,
        } => {
            let contents = Contents {
                parts: blobs(&config, &layers),
                platforms: Vec::new(),
            };
            (contents, media_type)
        }
        Manifest::Index {
            media_type,
            manifests,
        } => {
            if manifests.len() > DESCRIPTIONS_MAX {
                return Err(invalid("an image of more platforms than this build reads"));
            }
            let platforms = manifests.iter().filter_map(|one| one.platform.as_ref());
            let platforms = platforms.filter_map(platform).collect();
            let image = &image;
            let each = manifests.into_iter().map(|one| async move {
                let named = one.digest.as_str();
                let (body, _) = registry.manifest_bytes(image, named).await?;
                match read(&body)? {
                    Manifest::Image { config, layers, .. } => {
                        let mut parts = blobs(&config, &layers);
                        parts.push(part(PartRole::Manifest, &one));
                        Ok(parts)
                    }
                    Manifest::Index { .. } => Err(invalid("a list of images inside another")),
                }
            });
            // In the order of the list, so that two readings of one image are
            // the same.
            let each: Vec<Vec<Part>> = futures::stream::iter(each)
                .buffered(AT_ONCE)
                .try_collect()
                .await?;
            let contents = Contents {
                parts: each.into_iter().flatten().collect(),
                platforms,
            };
            (contents, media_type)
        }
    };
    let sum = digest
        .parse()
        .map_err(|error| invalid(format!("a digest: {error}")))?;
    contents.parts.push(Part {
        role: PartRole::Root,
        sum: Some(sum),
        size: Some(body.len() as u64),
        media_type,
        file: None,
    });
    Ok(contents)
}
