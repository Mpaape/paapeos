//! A registry of the OCI distribution API, by its address (ADR 91).
//!
//! The specification has no list of repositories. `/v2/_catalog` is older
//! than it and many registries answer it; the large public ones do not, and
//! there `options.images` gives the names.

use super::{images, lines, names, read_only, Whereabouts, AT_ONCE};
use crate::http::HttpSettings;
use crate::oci::{Host, OciRegistry};
use futures::{StreamExt, TryStreamExt};
use paapeos_core::config::ServiceEntry;
use paapeos_core::packages::{
    Contents, Held, Limits, Lists, Offer, PackageKind, PackageRef, PackageRepository, Page, Way,
};
use paapeos_core::ports::{ProviderError, ProviderResult};
use paapeos_core::updates::{ImageRef, Registry};
use std::net::IpAddr;

/// How many repositories one page is of: each is a request for its tags.
const NAMES: usize = 20;

/// A registry of the OCI distribution API.
pub struct RegistryPackages {
    at: Whereabouts,
    /// Its name as image references write it: `docker.io` is not where
    /// Docker Hub answers.
    host: String,
    registry: OciRegistry,
    /// The names of `options.images`, when they are given.
    names: Option<Vec<String>>,
}

impl RegistryPackages {
    /// The registry `entry` describes.
    ///
    /// # Errors
    ///
    /// The setting that is wrong, in a sentence.
    pub fn new(entry: &ServiceEntry, http: &HttpSettings) -> Result<RegistryPackages, String> {
        let url = entry.url.as_deref().unwrap_or_default();
        let at = Whereabouts::of(entry, url)?;
        if at.asked.path() != "/" || at.public.path() != "/" {
            return Err("a registry is a host and a port, without a path".into());
        }
        let host = super::host_of(&at.asked);
        let names = names(entry, "images", PackageKind::Image)?;
        if names.is_none() && ["docker.io", "ghcr.io"].contains(&host.as_str()) {
            return Err(format!(
                "{host} does not list what it holds: options.images must name the images, as \"owner/name\""
            ));
        }
        let access = Host {
            user: entry.string("username").map_err(|e| e.to_string())?,
            token_file: entry.token_file.clone(),
            allow_http: at.asked.scheme() == "http",
        };
        let registry = OciRegistry::one(&host, access, http).map_err(|e| e.to_string())?;
        Ok(RegistryPackages {
            at,
            host,
            registry,
            names,
        })
    }

    /// The tags of the image `name`; none when the registry lists the name
    /// and has nothing under it, as after the last tag was deleted.
    async fn tags(&self, name: &str) -> ProviderResult<Vec<String>> {
        let image = ImageRef {
            registry: self.host.clone(),
            repository: name.to_string(),
            tag: None,
            digest: None,
        };
        match self.registry.tags(&image).await {
            Err(ProviderError::NotFound(_)) if self.names.is_none() => Ok(Vec::new()),
            tags => tags,
        }
    }
}

#[paapeos_core::async_trait]
impl PackageRepository for RegistryPackages {
    fn address(&self) -> String {
        crate::http::base(self.at.public.as_str())
    }

    fn image_host(&self) -> Option<String> {
        Some(self.at.public_host())
    }

    async fn resolved(&self) -> Vec<IpAddr> {
        self.at.resolved().await
    }

    fn limits(&self) -> Limits {
        self.at.limits
    }

    async fn offers(&self) -> ProviderResult<Vec<Offer>> {
        let lists = match self.names {
            Some(_) => Lists::Named,
            None => Lists::All,
        };
        Ok(vec![read_only(PackageKind::Image, lists)])
    }

    async fn list(&self, kind: PackageKind, after: Option<&str>) -> ProviderResult<Page> {
        if kind != PackageKind::Image {
            return Err(ProviderError::Unsupported(
                "a container registry keeps images".into(),
            ));
        }
        let (names, more) = match &self.names {
            Some(names) => {
                let rest: Vec<&String> = names
                    .iter()
                    .filter(|name| after.is_none_or(|after| name.as_str() > after))
                    .collect();
                let page = rest.iter().take(NAMES).map(|name| (*name).clone());
                (page.collect(), rest.len() > NAMES)
            }
            None => self.registry.catalog(&self.host, after, NAMES).await?,
        };
        // A registry that repeats a page would be read for ever.
        let next = names
            .last()
            .filter(|last| more && after != Some(last.as_str()))
            .cloned();
        let mut page = Page {
            next,
            ..Page::default()
        };
        // Named first: a name that is none is never put in an address.
        let (known, unknown): (Vec<String>, Vec<String>) =
            names.into_iter().partition(|name| kind.is_name(name));
        page.left_out = unknown.len() as u64;
        let tags = known.into_iter().map(|name| async {
            let tags = self.tags(&name).await?;
            Ok::<_, ProviderError>((name, tags))
        });
        let tags: Vec<(String, Vec<String>)> = futures::stream::iter(tags)
            .buffered(AT_ONCE)
            .try_collect()
            .await?;
        for (name, tags) in tags {
            for tag in tags {
                match PackageRef::new(kind, &self.at.id, &name, tag) {
                    Ok(package) => page.held.push(Held {
                        package,
                        sent_at: None,
                        sent_by: None,
                        url: None,
                    }),
                    Err(_) => page.left_out += 1,
                }
            }
        }
        Ok(page)
    }

    async fn contents(&self, package: &PackageRef) -> ProviderResult<Contents> {
        images::contents(&self.registry, &self.host, package).await
    }

    async fn ways(
        &self,
        _kind: PackageKind,
        package: Option<&PackageRef>,
    ) -> ProviderResult<Vec<Way>> {
        Ok(lines::images(&self.at, package))
    }
}

#[cfg(test)]
mod tests;
